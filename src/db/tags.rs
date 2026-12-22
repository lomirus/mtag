use super::types::{
    InheritedTagActionRequest, InheritedTagActionResult, RootTagMutationResult,
};
use super::{Database, now_ts};
use anyhow::{Result, anyhow};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{HashMap, HashSet};

pub const AUTO_ASPECT_DIM: &str = "@aspect";
pub(super) const ASPECT_ID_LANDSCAPE: i64 = -1;
pub(super) const ASPECT_ID_PORTRAIT: i64 = -2;
pub(super) const ASPECT_ID_SQUARE: i64 = -3;

/// Parse "dimension:name" (supports full-width colon), defaulting to "tag" dimension
pub fn parse_tag_spec(raw: &str) -> Result<(String, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(anyhow!("Tag cannot be empty"));
    }
    let normalized = trimmed.replace('：', ":");
    if let Some((dim, name)) = normalized.split_once(':') {
        let dim = dim.trim();
        let name = name.trim();
        if dim.is_empty() || name.is_empty() {
            return Err(anyhow!(
                "Invalid tag format '{}', expected dimension:name",
                raw
            ));
        }
        Ok((dim.to_string(), name.to_string()))
    } else {
        Ok(("tag".to_string(), trimmed.to_string()))
    }
}

pub fn format_tag_full(dimension: &str, name: &str) -> String {
    format!("{}:{}", dimension, name)
}

pub fn derive_aspect(width: Option<i64>, height: Option<i64>) -> Option<(i64, &'static str)> {
    match (width, height) {
        (Some(w), Some(h)) if w > 0 && h > 0 => {
            if w > h {
                Some((ASPECT_ID_LANDSCAPE, "landscape"))
            } else if h > w {
                Some((ASPECT_ID_PORTRAIT, "portrait"))
            } else {
                Some((ASPECT_ID_SQUARE, "square"))
            }
        }
        _ => None,
    }
}

pub(super) fn aspect_info_by_id(id: i64) -> Option<&'static str> {
    match id {
        ASPECT_ID_LANDSCAPE => Some("landscape"),
        ASPECT_ID_PORTRAIT => Some("portrait"),
        ASPECT_ID_SQUARE => Some("square"),
        _ => None,
    }
}

/// Normalize filter tag specs for built-in virtual aspect dimension (supports @aspect / aspect / 画幅 / 畫幅 aliases)
pub(super) fn normalize_filter_tag(raw: &str, auto_aspect_active: bool) -> Option<String> {
    let (dim, name) = parse_tag_spec(raw).ok()?;
    let dim_l = dim.to_ascii_lowercase();
    let is_aspect_dim = dim_l == AUTO_ASPECT_DIM
        || (auto_aspect_active && matches!(dim_l.as_str(), "aspect" | "画幅" | "畫幅"));
    if is_aspect_dim {
        let val = match name.to_ascii_lowercase().as_str() {
            "landscape" | "horizontal" | "横屏" | "橫屏" | "横向" | "橫向" => "landscape",
            "portrait" | "vertical" | "竖屏" | "豎屏" | "竖向" | "直向" => "portrait",
            "square" | "方形" => "square",
            _ => return Some(format_tag_full(&dim, &name)),
        };
        return Some(format_tag_full(AUTO_ASPECT_DIM, val));
    }
    Some(format_tag_full(&dim, &name))
}

pub(super) fn load_single_dims(conn: &Connection, root_id: i64) -> Result<HashSet<String>> {
    let mut stmt = conn.prepare(
        "SELECT dimension FROM root_tag_rules WHERE root_id = ?1 AND single = 1",
    )?;
    let mut dims = HashSet::new();
    for row in stmt.query_map(params![root_id], |r| r.get::<_, String>(0))? {
        dims.insert(row?);
    }
    Ok(dims)
}

pub(super) fn check_intra_list_single_conflicts(
    parsed: &[(String, String)],
    single_dims: &HashSet<String>,
) -> Result<()> {
    let mut seen: HashMap<&str, &str> = HashMap::new();
    for (dim, name) in parsed {
        if single_dims.contains(dim) {
            if let Some(&prev) = seen.get(dim.as_str()) {
                if prev != name.as_str() {
                    return Err(anyhow!(
                        "Single-value dimension '{}' cannot have multiple values ('{}:{}', '{}:{}')",
                        dim,
                        dim,
                        prev,
                        dim,
                        name
                    ));
                }
            } else {
                seen.insert(dim.as_str(), name.as_str());
            }
        }
    }
    Ok(())
}

fn collect_folder_ancestors(conn: &Connection, start_folder_id: i64) -> Result<Vec<(i64, String)>> {
    let mut chain = Vec::new();
    let mut cur = Some(start_folder_id);
    let mut guard = 0;
    while let Some(fid) = cur {
        let row: Option<(Option<i64>, String)> = conn
            .query_row(
                "SELECT parent_id, name FROM folders WHERE id = ?1",
                params![fid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((parent_id, name)) = row else {
            break;
        };
        chain.push((fid, name));
        cur = parent_id;
        guard += 1;
        if guard > 128 {
            break;
        }
    }
    Ok(chain)
}

pub(super) fn validate_file_single_tag(
    conn: &Connection,
    file_id: i64,
    folder_id: i64,
    dim: &str,
    name: &str,
) -> Result<()> {
    let own_conflict: Option<String> = conn
        .query_row(
            "SELECT t.name
             FROM file_tags ft
             JOIN tags t ON t.id = ft.tag_id
             WHERE ft.file_id = ?1 AND t.dimension = ?2 AND t.name != ?3
             LIMIT 1",
            params![file_id, dim, name],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(existing) = own_conflict {
        return Err(anyhow!(
            "Single-value dimension '{}' already has '{}:{}' on this file. Switch or remove it first.",
            dim,
            dim,
            existing
        ));
    }

    for (anc_id, anc_name) in collect_folder_ancestors(conn, folder_id)? {
        let anc_val: Option<String> = conn
            .query_row(
                "SELECT t.name
                 FROM folder_tags ft
                 JOIN tags t ON t.id = ft.tag_id
                 WHERE ft.folder_id = ?1 AND t.dimension = ?2
                 LIMIT 1",
                params![anc_id, dim],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(existing) = anc_val {
            return Err(anyhow!(
                "Single-value dimension '{}' is already inherited as '{}:{}' from folder '{}'. Switch or remove it from the inherited tag instead.",
                dim,
                dim,
                existing,
                anc_name
            ));
        }
    }
    Ok(())
}

pub(super) fn validate_folder_single_tag(
    conn: &Connection,
    folder_id: i64,
    dim: &str,
    name: &str,
) -> Result<()> {
    let own_conflict: Option<String> = conn
        .query_row(
            "SELECT t.name
             FROM folder_tags ft
             JOIN tags t ON t.id = ft.tag_id
             WHERE ft.folder_id = ?1 AND t.dimension = ?2 AND t.name != ?3
             LIMIT 1",
            params![folder_id, dim, name],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(existing) = own_conflict {
        return Err(anyhow!(
            "Single-value dimension '{}' already has '{}:{}' on this folder. Switch or remove it first.",
            dim,
            dim,
            existing
        ));
    }

    for (anc_id, anc_name) in collect_folder_ancestors(conn, folder_id)?
        .into_iter()
        .skip(1)
    {
        let anc_val: Option<String> = conn
            .query_row(
                "SELECT t.name
                 FROM folder_tags ft
                 JOIN tags t ON t.id = ft.tag_id
                 WHERE ft.folder_id = ?1 AND t.dimension = ?2
                 LIMIT 1",
                params![anc_id, dim],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(existing) = anc_val {
            return Err(anyhow!(
                "Single-value dimension '{}' is already inherited as '{}:{}' from folder '{}'. Switch or remove it from the inherited tag instead.",
                dim,
                dim,
                existing,
                anc_name
            ));
        }
    }

    let sub_folder_conflict: Option<(String, String)> = conn
        .query_row(
            "WITH RECURSIVE sub(id) AS (
               SELECT id FROM folders WHERE parent_id = ?1
               UNION ALL
               SELECT f.id FROM folders f JOIN sub s ON f.parent_id = s.id
             )
             SELECT d.name, t.name
             FROM sub
             JOIN folders d ON d.id = sub.id
             JOIN folder_tags ft ON ft.folder_id = sub.id
             JOIN tags t ON t.id = ft.tag_id
             WHERE t.dimension = ?2
             LIMIT 1",
            params![folder_id, dim],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((sub_name, existing)) = sub_folder_conflict {
        return Err(anyhow!(
            "Cannot set single-value tag '{}:{}' on this folder because subfolder '{}' already has '{}:{}'.",
            dim,
            name,
            sub_name,
            dim,
            existing
        ));
    }

    let sub_file_conflict: Option<(String, String)> = conn
        .query_row(
            "WITH RECURSIVE sub(id) AS (
               SELECT ?1
               UNION ALL
               SELECT f.id FROM folders f JOIN sub s ON f.parent_id = s.id
             )
             SELECT f.filename, t.name
             FROM files f
             JOIN sub ON f.folder_id = sub.id
             JOIN file_tags ft ON ft.file_id = f.id
             JOIN tags t ON t.id = ft.tag_id
             WHERE f.missing = 0 AND t.dimension = ?2
             LIMIT 1",
            params![folder_id, dim],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((fname, existing)) = sub_file_conflict {
        return Err(anyhow!(
            "Cannot set single-value tag '{}:{}' on this folder because file '{}' already has '{}:{}'.",
            dim,
            name,
            fname,
            dim,
            existing
        ));
    }

    Ok(())
}

fn ensure_tag_conn(conn: &Connection, dimension: &str, name: &str) -> Result<i64> {
    if let Some(id) = conn
        .query_row(
            "SELECT id FROM tags WHERE dimension = ?1 AND name = ?2",
            params![dimension, name],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
    {
        return Ok(id);
    }
    conn.execute(
        "INSERT INTO tags (dimension, name) VALUES (?1, ?2)",
        params![dimension, name],
    )?;
    Ok(conn.last_insert_rowid())
}

impl Database {
    pub fn ensure_tag(&self, dimension: &str, name: &str) -> Result<i64> {
        ensure_tag_conn(&self.conn, dimension, name)
    }

    pub fn add_file_tags(&self, file_id: i64, raw_tags: &[String], source: &str) -> Result<Vec<i64>> {
        let file_info: Option<(i64, i64)> = self
            .conn
            .query_row(
                "SELECT root_id, folder_id FROM files WHERE id = ?1",
                params![file_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((root_id, folder_id)) = file_info else {
            return Err(anyhow!("File ID {} not found", file_id));
        };

        let mut parsed = Vec::with_capacity(raw_tags.len());
        for raw in raw_tags {
            parsed.push(parse_tag_spec(raw)?);
        }

        let single_dims = load_single_dims(&self.conn, root_id)?;
        if !single_dims.is_empty() {
            check_intra_list_single_conflicts(&parsed, &single_dims)?;
            for (dim, name) in &parsed {
                if single_dims.contains(dim) {
                    validate_file_single_tag(&self.conn, file_id, folder_id, dim, name)?;
                }
            }
        }

        let ts = now_ts();
        let mut ids = Vec::new();
        for (dim, name) in &parsed {
            let tag_id = self.ensure_tag(dim, name)?;
            // Protect manual tags from being overwritten by AI source
            self.conn.execute(
                "INSERT INTO file_tags (file_id, tag_id, source, created_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(file_id, tag_id) DO UPDATE SET
                   source = CASE WHEN file_tags.source = 'manual' THEN 'manual' ELSE excluded.source END",
                params![file_id, tag_id, source, ts],
            )?;
            ids.push(tag_id);
        }
        Ok(ids)
    }

    pub fn remove_file_tag(&self, file_id: i64, raw_tag: &str) -> Result<()> {
        let (dim, name) = parse_tag_spec(raw_tag)?;
        self.conn.execute(
            "DELETE FROM file_tags
             WHERE file_id = ?1
               AND tag_id IN (SELECT id FROM tags WHERE dimension = ?2 AND name = ?3)",
            params![file_id, dim, name],
        )?;
        Ok(())
    }

    pub fn remove_file_tag_by_id(&self, file_id: i64, tag_id: i64) -> Result<()> {
        self.conn.execute(
            "DELETE FROM file_tags WHERE file_id = ?1 AND tag_id = ?2",
            params![file_id, tag_id],
        )?;
        Ok(())
    }

    pub fn add_folder_tags(
        &self,
        folder_id: i64,
        raw_tags: &[String],
        source: &str,
    ) -> Result<Vec<i64>> {
        let root_id: Option<i64> = self
            .conn
            .query_row(
                "SELECT root_id FROM folders WHERE id = ?1",
                params![folder_id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(root_id) = root_id else {
            return Err(anyhow!("Folder ID {} not found", folder_id));
        };

        let mut parsed = Vec::with_capacity(raw_tags.len());
        for raw in raw_tags {
            parsed.push(parse_tag_spec(raw)?);
        }

        let single_dims = load_single_dims(&self.conn, root_id)?;
        if !single_dims.is_empty() {
            check_intra_list_single_conflicts(&parsed, &single_dims)?;
            for (dim, name) in &parsed {
                if single_dims.contains(dim) {
                    validate_folder_single_tag(&self.conn, folder_id, dim, name)?;
                }
            }
        }

        let ts = now_ts();
        let mut ids = Vec::new();
        for (dim, name) in &parsed {
            let tag_id = self.ensure_tag(dim, name)?;
            self.conn.execute(
                "INSERT INTO folder_tags (folder_id, tag_id, source, created_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(folder_id, tag_id) DO UPDATE SET
                   source = CASE WHEN folder_tags.source = 'manual' THEN 'manual' ELSE excluded.source END",
                params![folder_id, tag_id, source, ts],
            )?;
            ids.push(tag_id);
        }
        Ok(ids)
    }

    pub fn remove_folder_tag_by_id(&self, folder_id: i64, tag_id: i64) -> Result<()> {
        self.conn.execute(
            "DELETE FROM folder_tags WHERE folder_id = ?1 AND tag_id = ?2",
            params![folder_id, tag_id],
        )?;
        Ok(())
    }

    pub fn remove_folder_tag(&self, folder_id: i64, raw_tag: &str) -> Result<()> {
        let (dim, name) = parse_tag_spec(raw_tag)?;
        self.conn.execute(
            "DELETE FROM folder_tags
             WHERE folder_id = ?1
               AND tag_id IN (SELECT id FROM tags WHERE dimension = ?2 AND name = ?3)",
            params![folder_id, dim, name],
        )?;
        Ok(())
    }

    /// Delete or replace (for single-value dimensions) an inherited tag on a file or subfolder.
    /// - `scope = "folder"`: deletes or replaces the tag directly on `source_folder_id`.
    /// - `scope = "item"`: removes the tag from all owning ancestors along the path and pushes
    ///   it down to the minimal cover of sibling folders/files (excluding the target item), then
    ///   optionally attaches `new_value` to the target item itself.
    pub fn apply_inherited_tag_action(
        &mut self,
        req: &InheritedTagActionRequest,
    ) -> Result<InheritedTagActionResult> {
        if req.target_type != "file" && req.target_type != "folder" {
            return Err(anyhow!(
                "Invalid target_type '{}', expected 'file' or 'folder'",
                req.target_type
            ));
        }
        if req.scope != "folder" && req.scope != "item" {
            return Err(anyhow!(
                "Invalid scope '{}', expected 'folder' or 'item'",
                req.scope
            ));
        }

        let tag_info: Option<(String, String)> = self
            .conn
            .query_row(
                "SELECT dimension, name FROM tags WHERE id = ?1",
                params![req.tag_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((dim, old_name)) = tag_info else {
            return Err(anyhow!("Tag ID {} not found", req.tag_id));
        };

        let (root_id, start_folder_id): (i64, i64) = if req.target_type == "file" {
            let row: Option<(i64, i64)> = self
                .conn
                .query_row(
                    "SELECT root_id, folder_id FROM files WHERE id = ?1",
                    params![req.target_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            row.ok_or_else(|| anyhow!("File ID {} not found", req.target_id))?
        } else {
            let row: Option<(i64, Option<i64>)> = self
                .conn
                .query_row(
                    "SELECT root_id, parent_id FROM folders WHERE id = ?1",
                    params![req.target_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let (rid, parent_id) =
                row.ok_or_else(|| anyhow!("Folder ID {} not found", req.target_id))?;
            let pid = parent_id.ok_or_else(|| {
                anyhow!("Root folder {} has no parent folder to inherit tags from", req.target_id)
            })?;
            (rid, pid)
        };

        let ancestors = collect_folder_ancestors(&self.conn, start_folder_id)?;
        if !ancestors.iter().any(|(fid, _)| *fid == req.source_folder_id) {
            return Err(anyhow!(
                "Folder ID {} is not an ancestor of {} #{}",
                req.source_folder_id,
                req.target_type,
                req.target_id
            ));
        }

        let single_dims = load_single_dims(&self.conn, root_id)?;
        let replacement: Option<String> = match req.new_value.as_deref() {
            Some(raw) => {
                let mut val = raw.trim();
                let prefix_ascii = format!("{}:", dim);
                let prefix_full = format!("{}：", dim);
                if let Some(stripped) = val.strip_prefix(&prefix_ascii) {
                    val = stripped.trim();
                } else if let Some(stripped) = val.strip_prefix(&prefix_full) {
                    val = stripped.trim();
                }
                if val.is_empty() {
                    return Err(anyhow!("New tag value cannot be empty"));
                }
                if !single_dims.contains(&dim) {
                    return Err(anyhow!(
                        "Replacing an inherited tag is only supported for single-value dimensions"
                    ));
                }
                if val == old_name {
                    return Ok(InheritedTagActionResult::default());
                }
                Some(val.to_string())
            }
            None => None,
        };

        let tx = self.conn.transaction()?;
        let ts = now_ts();
        let mut updated_folders: HashSet<i64> = HashSet::new();
        let mut updated_files: HashSet<i64> = HashSet::new();

        if req.scope == "folder" {
            let deleted = tx.execute(
                "DELETE FROM folder_tags WHERE folder_id = ?1 AND tag_id = ?2",
                params![req.source_folder_id, req.tag_id],
            )?;
            if deleted == 0 {
                return Err(anyhow!(
                    "Folder ID {} does not directly own tag '{}:{}'",
                    req.source_folder_id,
                    dim,
                    old_name
                ));
            }
            updated_folders.insert(req.source_folder_id);

            if let Some(ref new_val) = replacement {
                validate_folder_single_tag(&tx, req.source_folder_id, &dim, new_val)?;
                let new_tag_id = ensure_tag_conn(&tx, &dim, new_val)?;
                tx.execute(
                    "INSERT INTO folder_tags (folder_id, tag_id, source, created_at)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(folder_id, tag_id) DO UPDATE SET
                       source = CASE WHEN folder_tags.source = 'manual' THEN 'manual' ELSE excluded.source END",
                    params![req.source_folder_id, new_tag_id, req.source, ts],
                )?;
            }
        } else {
            // Find every ancestor along the path that directly owns req.tag_id
            let mut owner_sources: HashMap<i64, String> = HashMap::new();
            let mut top_idx: Option<usize> = None;
            for (idx, (anc_id, _)) in ancestors.iter().enumerate() {
                let src: Option<String> = tx
                    .query_row(
                        "SELECT source FROM folder_tags WHERE folder_id = ?1 AND tag_id = ?2",
                        params![anc_id, req.tag_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(s) = src {
                    owner_sources.insert(*anc_id, s);
                    top_idx = Some(idx);
                }
            }
            let Some(top_idx) = top_idx else {
                return Err(anyhow!(
                    "Tag '{}:{}' is not inherited from any ancestor folder",
                    dim,
                    old_name
                ));
            };

            // Downward chain from topmost owning ancestor to immediate parent of target
            let down_path: Vec<i64> = (0..=top_idx).rev().map(|i| ancestors[i].0).collect();
            let mut cur_source = owner_sources
                .get(&down_path[0])
                .cloned()
                .unwrap_or_else(|| "manual".to_string());

            for (i, &cur_fid) in down_path.iter().enumerate() {
                if let Some(src) = owner_sources.get(&cur_fid) {
                    cur_source = src.clone();
                    tx.execute(
                        "DELETE FROM folder_tags WHERE folder_id = ?1 AND tag_id = ?2",
                        params![cur_fid, req.tag_id],
                    )?;
                    updated_folders.insert(cur_fid);
                }

                let is_last_level = i + 1 == down_path.len();
                let excluded_subfolder = if !is_last_level {
                    Some(down_path[i + 1])
                } else if req.target_type == "folder" {
                    Some(req.target_id)
                } else {
                    None
                };
                let excluded_file = if is_last_level && req.target_type == "file" {
                    Some(req.target_id)
                } else {
                    None
                };

                // Minimal cover: tag sibling subfolders directly instead of recursing into their children
                let child_folders: Vec<i64> = {
                    let mut stmt =
                        tx.prepare("SELECT id FROM folders WHERE parent_id = ?1")?;
                    let rows = stmt.query_map(params![cur_fid], |r| r.get(0))?;
                    rows.collect::<rusqlite::Result<Vec<_>>>()?
                };
                for sub_id in child_folders {
                    if Some(sub_id) == excluded_subfolder {
                        continue;
                    }
                    let already_has: bool = tx
                        .query_row(
                            "SELECT 1 FROM folder_tags WHERE folder_id = ?1 AND tag_id = ?2",
                            params![sub_id, req.tag_id],
                            |_| Ok(()),
                        )
                        .optional()?
                        .is_some();
                    if !already_has {
                        tx.execute(
                            "INSERT INTO folder_tags (folder_id, tag_id, source, created_at)
                             VALUES (?1, ?2, ?3, ?4)
                             ON CONFLICT(folder_id, tag_id) DO UPDATE SET
                               source = CASE WHEN folder_tags.source = 'manual' THEN 'manual' ELSE excluded.source END",
                            params![sub_id, req.tag_id, cur_source, ts],
                        )?;
                        updated_folders.insert(sub_id);
                    }
                }

                // Tag direct sibling active files at this level
                let direct_files: Vec<i64> = {
                    let mut stmt = tx.prepare(
                        "SELECT id FROM files WHERE folder_id = ?1 AND missing = 0",
                    )?;
                    let rows = stmt.query_map(params![cur_fid], |r| r.get(0))?;
                    rows.collect::<rusqlite::Result<Vec<_>>>()?
                };
                for fid in direct_files {
                    if Some(fid) == excluded_file {
                        continue;
                    }
                    let already_has: bool = tx
                        .query_row(
                            "SELECT 1 FROM file_tags WHERE file_id = ?1 AND tag_id = ?2",
                            params![fid, req.tag_id],
                            |_| Ok(()),
                        )
                        .optional()?
                        .is_some();
                    if !already_has {
                        tx.execute(
                            "INSERT INTO file_tags (file_id, tag_id, source, created_at)
                             VALUES (?1, ?2, ?3, ?4)
                             ON CONFLICT(file_id, tag_id) DO UPDATE SET
                               source = CASE WHEN file_tags.source = 'manual' THEN 'manual' ELSE excluded.source END",
                            params![fid, req.tag_id, cur_source, ts],
                        )?;
                        updated_files.insert(fid);
                    }
                }
            }

            if let Some(ref new_val) = replacement {
                let new_tag_id = ensure_tag_conn(&tx, &dim, new_val)?;
                if req.target_type == "file" {
                    validate_file_single_tag(&tx, req.target_id, start_folder_id, &dim, new_val)?;
                    tx.execute(
                        "INSERT INTO file_tags (file_id, tag_id, source, created_at)
                         VALUES (?1, ?2, ?3, ?4)
                         ON CONFLICT(file_id, tag_id) DO UPDATE SET
                           source = CASE WHEN file_tags.source = 'manual' THEN 'manual' ELSE excluded.source END",
                        params![req.target_id, new_tag_id, req.source, ts],
                    )?;
                    updated_files.insert(req.target_id);
                } else {
                    validate_folder_single_tag(&tx, req.target_id, &dim, new_val)?;
                    tx.execute(
                        "INSERT INTO folder_tags (folder_id, tag_id, source, created_at)
                         VALUES (?1, ?2, ?3, ?4)
                         ON CONFLICT(folder_id, tag_id) DO UPDATE SET
                           source = CASE WHEN folder_tags.source = 'manual' THEN 'manual' ELSE excluded.source END",
                        params![req.target_id, new_tag_id, req.source, ts],
                    )?;
                    updated_folders.insert(req.target_id);
                }
            }
        }

        tx.execute(
            "DELETE FROM tags
             WHERE id NOT IN (SELECT DISTINCT tag_id FROM file_tags)
               AND id NOT IN (SELECT DISTINCT tag_id FROM folder_tags)",
            [],
        )?;
        tx.commit()?;

        Ok(InheritedTagActionResult {
            folders_updated: updated_folders.len(),
            files_updated: updated_files.len(),
        })
    }

    /// Rename a tag across all files and folders belonging to `root_id`.
    /// Other mounted roots sharing the same global tag row are untouched.
    /// If the target tag already exists in `root_id`, assignments are merged cleanly.
    pub fn rename_root_tag(
        &mut self,
        root_id: i64,
        tag_id: i64,
        new_name: &str,
    ) -> Result<RootTagMutationResult> {
        if self.get_root(root_id)?.is_none() {
            return Err(anyhow!("Root ID {} not found", root_id));
        }
        if tag_id <= 0 {
            return Err(anyhow!("Built-in derived tags cannot be renamed"));
        }

        let tag_info: Option<(String, String)> = self
            .conn
            .query_row(
                "SELECT dimension, name FROM tags WHERE id = ?1",
                params![tag_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((dim, old_name)) = tag_info else {
            return Err(anyhow!("Tag ID {} not found", tag_id));
        };
        if dim == AUTO_ASPECT_DIM {
            return Err(anyhow!("Built-in derived tags cannot be renamed"));
        }

        let mut val = new_name.trim();
        let prefix_ascii = format!("{}:", dim);
        let prefix_full = format!("{}：", dim);
        if let Some(stripped) = val.strip_prefix(&prefix_ascii) {
            val = stripped.trim();
        } else if let Some(stripped) = val.strip_prefix(&prefix_full) {
            val = stripped.trim();
        }
        if val.is_empty() {
            return Err(anyhow!("New tag name cannot be empty"));
        }

        let old_full = format_tag_full(&dim, &old_name);
        let new_full = format_tag_full(&dim, val);
        if val == old_name {
            return Ok(RootTagMutationResult {
                root_id,
                dimension: dim,
                old_name,
                new_name: Some(val.to_string()),
                old_full,
                new_full: Some(new_full),
                new_tag_id: Some(tag_id),
                files_updated: 0,
                folders_updated: 0,
                merged: false,
                rule_updated: false,
            });
        }

        let tx = self.conn.transaction()?;
        let existing_target_id: Option<i64> = tx
            .query_row(
                "SELECT id FROM tags WHERE dimension = ?1 AND name = ?2",
                params![dim, val],
                |r| r.get(0),
            )
            .optional()?;

        let merged = if let Some(tid) = existing_target_id {
            let in_files: bool = tx
                .query_row(
                    "SELECT 1 FROM file_tags ft
                     JOIN files f ON f.id = ft.file_id
                     WHERE f.root_id = ?1 AND ft.tag_id = ?2
                     LIMIT 1",
                    params![root_id, tid],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            let in_folders: bool = if in_files {
                true
            } else {
                tx.query_row(
                    "SELECT 1 FROM folder_tags ft
                     JOIN folders d ON d.id = ft.folder_id
                     WHERE d.root_id = ?1 AND ft.tag_id = ?2
                     LIMIT 1",
                    params![root_id, tid],
                    |_| Ok(()),
                )
                .optional()?
                .is_some()
            };
            in_files || in_folders
        } else {
            false
        };

        let new_tag_id = match existing_target_id {
            Some(tid) => tid,
            None => ensure_tag_conn(&tx, &dim, val)?,
        };

        tx.execute(
            "INSERT INTO file_tags (file_id, tag_id, source, created_at)
             SELECT ft.file_id, ?1, ft.source, ft.created_at
             FROM file_tags ft
             JOIN files f ON f.id = ft.file_id
             WHERE f.root_id = ?2 AND ft.tag_id = ?3
             ON CONFLICT(file_id, tag_id) DO UPDATE SET
               source = CASE WHEN file_tags.source = 'manual' THEN 'manual' ELSE excluded.source END",
            params![new_tag_id, root_id, tag_id],
        )?;
        let files_updated = tx.execute(
            "DELETE FROM file_tags
             WHERE tag_id = ?1
               AND file_id IN (SELECT id FROM files WHERE root_id = ?2)",
            params![tag_id, root_id],
        )?;

        tx.execute(
            "INSERT INTO folder_tags (folder_id, tag_id, source, created_at)
             SELECT ft.folder_id, ?1, ft.source, ft.created_at
             FROM folder_tags ft
             JOIN folders d ON d.id = ft.folder_id
             WHERE d.root_id = ?2 AND ft.tag_id = ?3
             ON CONFLICT(folder_id, tag_id) DO UPDATE SET
               source = CASE WHEN folder_tags.source = 'manual' THEN 'manual' ELSE excluded.source END",
            params![new_tag_id, root_id, tag_id],
        )?;
        let folders_updated = tx.execute(
            "DELETE FROM folder_tags
             WHERE tag_id = ?1
               AND folder_id IN (SELECT id FROM folders WHERE root_id = ?2)",
            params![tag_id, root_id],
        )?;

        let mut rule_updated = false;
        let existing_allowed: Option<String> = tx
            .query_row(
                "SELECT allowed_values FROM root_tag_rules WHERE root_id = ?1 AND dimension = ?2",
                params![root_id, dim],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(allowed_json) = existing_allowed {
            let allowed: Vec<String> = serde_json::from_str(&allowed_json).unwrap_or_default();
            if allowed.iter().any(|v| v == &old_name) {
                let mut next_allowed: Vec<String> = Vec::with_capacity(allowed.len());
                for v in allowed {
                    let mapped = if v == old_name { val.to_string() } else { v };
                    if !next_allowed.iter().any(|x| x == &mapped) {
                        next_allowed.push(mapped);
                    }
                }
                let next_json = serde_json::to_string(&next_allowed)?;
                tx.execute(
                    "UPDATE root_tag_rules SET allowed_values = ?1 WHERE root_id = ?2 AND dimension = ?3",
                    params![next_json, root_id, dim],
                )?;
                rule_updated = true;
            }
        }

        tx.execute(
            "DELETE FROM tags
             WHERE id NOT IN (SELECT DISTINCT tag_id FROM file_tags)
               AND id NOT IN (SELECT DISTINCT tag_id FROM folder_tags)",
            [],
        )?;
        tx.commit()?;

        Ok(RootTagMutationResult {
            root_id,
            dimension: dim,
            old_name,
            new_name: Some(val.to_string()),
            old_full,
            new_full: Some(new_full),
            new_tag_id: Some(new_tag_id),
            files_updated,
            folders_updated,
            merged,
            rule_updated,
        })
    }

    /// Delete a tag from all files and folders belonging to `root_id`.
    /// Other mounted roots sharing the same global tag row are untouched.
    pub fn delete_root_tag(
        &mut self,
        root_id: i64,
        tag_id: i64,
    ) -> Result<RootTagMutationResult> {
        if self.get_root(root_id)?.is_none() {
            return Err(anyhow!("Root ID {} not found", root_id));
        }
        if tag_id <= 0 {
            return Err(anyhow!("Built-in derived tags cannot be deleted"));
        }

        let tag_info: Option<(String, String)> = self
            .conn
            .query_row(
                "SELECT dimension, name FROM tags WHERE id = ?1",
                params![tag_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((dim, old_name)) = tag_info else {
            return Err(anyhow!("Tag ID {} not found", tag_id));
        };
        if dim == AUTO_ASPECT_DIM {
            return Err(anyhow!("Built-in derived tags cannot be deleted"));
        }

        let old_full = format_tag_full(&dim, &old_name);
        let tx = self.conn.transaction()?;
        let files_updated = tx.execute(
            "DELETE FROM file_tags
             WHERE tag_id = ?1
               AND file_id IN (SELECT id FROM files WHERE root_id = ?2)",
            params![tag_id, root_id],
        )?;
        let folders_updated = tx.execute(
            "DELETE FROM folder_tags
             WHERE tag_id = ?1
               AND folder_id IN (SELECT id FROM folders WHERE root_id = ?2)",
            params![tag_id, root_id],
        )?;

        tx.execute(
            "DELETE FROM tags
             WHERE id NOT IN (SELECT DISTINCT tag_id FROM file_tags)
               AND id NOT IN (SELECT DISTINCT tag_id FROM folder_tags)",
            [],
        )?;
        tx.commit()?;

        Ok(RootTagMutationResult {
            root_id,
            dimension: dim,
            old_name,
            new_name: None,
            old_full,
            new_full: None,
            new_tag_id: None,
            files_updated,
            folders_updated,
            merged: false,
            rule_updated: false,
        })
    }

    pub fn delete_unused_tags(&self) -> Result<usize> {
        let n = self.conn.execute(
            "DELETE FROM tags
             WHERE id NOT IN (SELECT DISTINCT tag_id FROM file_tags)
               AND id NOT IN (SELECT DISTINCT tag_id FROM folder_tags)",
            [],
        )?;
        Ok(n)
    }
}
