use super::types::{CheckIssue, CheckReport, FixOptions, FixReport, TagRule};
use super::{Database, join_root_rel};
use anyhow::Result;
use rusqlite::params;
use std::collections::{HashMap, HashSet};
use std::path::Path;

impl Database {
    /// Run lint & integrity checks against configured tag rules and library health
    pub fn check_library(&self, root_id: Option<i64>, verify_disk: bool) -> Result<CheckReport> {
        let ctx = self.load_context(root_id)?;
        let rules = self.list_root_rules(root_id)?;
        let mut rules_by_root: HashMap<i64, Vec<TagRule>> = HashMap::new();
        for rule in rules {
            rules_by_root.entry(rule.root_id).or_default().push(rule);
        }

        let mut issues: Vec<CheckIssue> = Vec::new();
        let mut checked_files = 0usize;

        // 1. Report files already marked missing in DB
        {
            let mut stmt = self.conn.prepare(
                "SELECT id, root_id, folder_id, rel_path FROM files WHERE missing = 1",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })?;
            for row in rows {
                let (fid, rid, did, rel_path) = row?;
                if let Some(target) = root_id {
                    if rid != target {
                        continue;
                    }
                }
                let root_name = ctx.root_names.get(&rid).cloned().unwrap_or_default();
                issues.push(CheckIssue {
                    severity: "warning".to_string(),
                    code: "missing_file".to_string(),
                    root_id: rid,
                    root_name,
                    file_id: Some(fid),
                    folder_id: Some(did),
                    rel_path,
                    dimension: None,
                    detail: "File was marked missing during the last scan".to_string(),
                });
            }
        }

        // 2. Inspect all active files
        {
            let mut stmt = self.conn.prepare(
                "SELECT id, root_id, folder_id, rel_path, media_type, width, height, duration_sec
                 FROM files WHERE missing = 0",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, Option<i64>>(5)?,
                    r.get::<_, Option<i64>>(6)?,
                    r.get::<_, Option<f64>>(7)?,
                ))
            })?;

            for row in rows {
                let (fid, rid, did, rel_path, media_type, width, height, duration_sec) = row?;
                if let Some(target) = root_id {
                    if rid != target {
                        continue;
                    }
                }
                checked_files += 1;
                let root_name = ctx.root_names.get(&rid).cloned().unwrap_or_default();

                // Disk existence verification (optional)
                if verify_disk {
                    if let Some(root_path) = ctx.root_paths.get(&rid) {
                        if !join_root_rel(root_path, &rel_path).is_file() {
                            issues.push(CheckIssue {
                                severity: "warning".to_string(),
                                code: "missing_file".to_string(),
                                root_id: rid,
                                root_name: root_name.clone(),
                                file_id: Some(fid),
                                folder_id: Some(did),
                                rel_path: rel_path.clone(),
                                dimension: None,
                                detail: "Source file no longer exists on disk".to_string(),
                            });
                        }
                    }
                }

                // Unprobed / possibly corrupted video metadata
                if media_type == "video"
                    && (width.unwrap_or(0) <= 0
                        || height.unwrap_or(0) <= 0
                        || duration_sec.unwrap_or(0.0) <= 0.0)
                {
                    issues.push(CheckIssue {
                        severity: "warning".to_string(),
                        code: "unprobed_media".to_string(),
                        root_id: rid,
                        root_name: root_name.clone(),
                        file_id: Some(fid),
                        folder_id: Some(did),
                        rel_path: rel_path.clone(),
                        dimension: None,
                        detail: "Video is missing probed resolution or duration metadata"
                            .to_string(),
                    });
                }

                let badges = ctx.build_file_badges(fid, did);

                // Tag rules check for this root
                if let Some(root_rules) = rules_by_root.get(&rid) {
                    let mut by_dim: HashMap<&str, Vec<&str>> = HashMap::new();
                    for b in &badges {
                        by_dim
                            .entry(b.dimension.as_str())
                            .or_default()
                            .push(b.name.as_str());
                    }

                    for rule in root_rules {
                        let vals = by_dim.get(rule.dimension.as_str());
                        let count = vals.map(|v| v.len()).unwrap_or(0);

                        if rule.required && count == 0 {
                            issues.push(CheckIssue {
                                severity: "error".to_string(),
                                code: "missing_required_dimension".to_string(),
                                root_id: rid,
                                root_name: root_name.clone(),
                                file_id: Some(fid),
                                folder_id: Some(did),
                                rel_path: rel_path.clone(),
                                dimension: Some(rule.dimension.clone()),
                                detail: format!(
                                    "Missing required dimension '{}'",
                                    rule.dimension
                                ),
                            });
                        }

                        if rule.single && count > 1 {
                            let joined = vals.map(|v| v.join(", ")).unwrap_or_default();
                            issues.push(CheckIssue {
                                severity: "error".to_string(),
                                code: "duplicate_single_dimension".to_string(),
                                root_id: rid,
                                root_name: root_name.clone(),
                                file_id: Some(fid),
                                folder_id: Some(did),
                                rel_path: rel_path.clone(),
                                dimension: Some(rule.dimension.clone()),
                                detail: format!(
                                    "Dimension '{}' allows only 1 value, found: {}",
                                    rule.dimension, joined
                                ),
                            });
                        }

                        if !rule.allowed_values.is_empty() {
                            if let Some(vs) = vals {
                                for &v in vs {
                                    if !rule.allowed_values.iter().any(|a| a == v) {
                                        issues.push(CheckIssue {
                                            severity: "error".to_string(),
                                            code: "invalid_tag_value".to_string(),
                                            root_id: rid,
                                            root_name: root_name.clone(),
                                            file_id: Some(fid),
                                            folder_id: Some(did),
                                            rel_path: rel_path.clone(),
                                            dimension: Some(rule.dimension.clone()),
                                            detail: format!(
                                                "Invalid value '{}' for '{}' (allowed: {})",
                                                v,
                                                rule.dimension,
                                                rule.allowed_values.join(", ")
                                            ),
                                        });
                                    }
                                }
                            }
                        }
                    }
                }

                // Redundant file-level tags already inherited from an ancestor folder
                if let Some(own_tags) = ctx.file_own_tags.get(&fid) {
                    if !own_tags.is_empty() {
                        let mut inherited_ids: HashSet<i64> = HashSet::new();
                        if let Some(chain) = ctx.ancestors.get(&did) {
                            for &anc in chain {
                                if let Some(ftags) = ctx.folder_own_tags.get(&anc) {
                                    for &(tid, _) in ftags {
                                        inherited_ids.insert(tid);
                                    }
                                }
                            }
                        }
                        for &(tid, _) in own_tags {
                            if inherited_ids.contains(&tid) {
                                if let Some((dim, name, _)) = ctx.tags_map.get(&tid) {
                                    issues.push(CheckIssue {
                                        severity: "warning".to_string(),
                                        code: "redundant_file_tag".to_string(),
                                        root_id: rid,
                                        root_name: root_name.clone(),
                                        file_id: Some(fid),
                                        folder_id: Some(did),
                                        rel_path: rel_path.clone(),
                                        dimension: Some(dim.clone()),
                                        detail: format!(
                                            "Tag '{}:{}' is already inherited from a parent folder",
                                            dim, name
                                        ),
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }

        issues.sort_by(|a, b| {
            let sev_ord = |s: &str| if s == "error" { 0 } else { 1 };
            sev_ord(&a.severity)
                .cmp(&sev_ord(&b.severity))
                .then_with(|| a.root_id.cmp(&b.root_id))
                .then_with(|| a.rel_path.cmp(&b.rel_path))
                .then_with(|| a.code.cmp(&b.code))
        });

        let error_count = issues.iter().filter(|i| i.severity == "error").count();
        let warning_count = issues.iter().filter(|i| i.severity == "warning").count();

        Ok(CheckReport {
            checked_files,
            error_count,
            warning_count,
            issues,
        })
    }

    /// Automatically fix safe integrity issues:
    /// - Optionally verify active files on disk and mark absent ones missing
    /// - Prune missing file records (and clean up empty folders, orphan tags, and stale thumbnails)
    /// - Remove redundant file-level tags already inherited from an ancestor folder
    pub fn fix_library(
        &mut self,
        root_id: Option<i64>,
        opts: FixOptions,
        thumbs_dir: Option<&Path>,
    ) -> Result<FixReport> {
        let mut pruned_missing_files = 0usize;
        let mut removed_redundant_tags = 0usize;
        let mut pruned_folders = 0usize;
        let mut pruned_orphan_tags = 0usize;
        let mut affected_roots: HashSet<i64> = HashSet::new();
        let mut removed_file_ids: Vec<i64> = Vec::new();

        // 1. Optional disk verification: mark absent active files as missing
        if opts.verify_disk {
            let ctx = self.load_context(root_id)?;
            let mut stmt = self
                .conn
                .prepare("SELECT id, root_id, rel_path FROM files WHERE missing = 0")?;
            let active: Vec<(i64, i64, String)> = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            drop(stmt);
            for (fid, rid, rel_path) in active {
                if let Some(target) = root_id {
                    if rid != target {
                        continue;
                    }
                }
                if let Some(root_path) = ctx.root_paths.get(&rid) {
                    if !join_root_rel(root_path, &rel_path).is_file() {
                        self.conn
                            .execute("UPDATE files SET missing = 1 WHERE id = ?1", params![fid])?;
                    }
                }
            }
        }

        // 2. Prune missing file records
        if opts.prune_missing {
            let mut stmt = self
                .conn
                .prepare("SELECT id, root_id FROM files WHERE missing = 1")?;
            let missing_rows: Vec<(i64, i64)> = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            drop(stmt);

            let tx = self.conn.transaction()?;
            for (fid, rid) in missing_rows {
                if let Some(target) = root_id {
                    if rid != target {
                        continue;
                    }
                }
                let n = tx.execute("DELETE FROM files WHERE id = ?1", params![fid])?;
                if n > 0 {
                    pruned_missing_files += n;
                    affected_roots.insert(rid);
                    removed_file_ids.push(fid);
                }
            }
            tx.commit()?;
        }

        // 3. Remove redundant file-level tags already inherited from ancestor folders
        if opts.remove_redundant {
            let ctx = self.load_context(root_id)?;
            let mut stmt = self
                .conn
                .prepare("SELECT id, root_id, folder_id FROM files WHERE missing = 0")?;
            let active_files: Vec<(i64, i64, i64)> = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            drop(stmt);

            let mut to_delete: Vec<(i64, i64)> = Vec::new();
            for (fid, rid, did) in active_files {
                if let Some(target) = root_id {
                    if rid != target {
                        continue;
                    }
                }
                let Some(own_tags) = ctx.file_own_tags.get(&fid) else {
                    continue;
                };
                if own_tags.is_empty() {
                    continue;
                }
                let mut inherited_ids: HashSet<i64> = HashSet::new();
                if let Some(chain) = ctx.ancestors.get(&did) {
                    for &anc in chain {
                        if let Some(ftags) = ctx.folder_own_tags.get(&anc) {
                            for &(tid, _) in ftags {
                                inherited_ids.insert(tid);
                            }
                        }
                    }
                }
                for &(tid, _) in own_tags {
                    if inherited_ids.contains(&tid) {
                        to_delete.push((fid, tid));
                    }
                }
            }

            if !to_delete.is_empty() {
                let tx = self.conn.transaction()?;
                for (fid, tid) in to_delete {
                    removed_redundant_tags += tx.execute(
                        "DELETE FROM file_tags WHERE file_id = ?1 AND tag_id = ?2",
                        params![fid, tid],
                    )?;
                }
                tx.commit()?;
            }
        }

        // 4. Prune empty folders & unreferenced orphan tags
        for rid in affected_roots {
            pruned_folders += self.prune_empty_folders(rid)?;
        }
        if pruned_missing_files > 0 || removed_redundant_tags > 0 {
            pruned_orphan_tags = self.conn.execute(
                "DELETE FROM tags
                 WHERE id NOT IN (SELECT DISTINCT tag_id FROM file_tags)
                   AND id NOT IN (SELECT DISTINCT tag_id FROM folder_tags)",
                [],
            )?;
        }

        // Best-effort cleanup of stale thumbnails for pruned files
        if let Some(tdir) = thumbs_dir {
            for fid in removed_file_ids {
                let thumb = tdir.join(format!("{}.jpg", fid));
                let _ = std::fs::remove_file(thumb);
            }
        }

        let remaining = self.check_library(root_id, false)?;
        Ok(FixReport {
            pruned_missing_files,
            removed_redundant_tags,
            pruned_folders,
            pruned_orphan_tags,
            remaining,
        })
    }
}
