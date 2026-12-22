use super::tags::{
    check_intra_list_single_conflicts, load_single_dims, parse_tag_spec, validate_file_single_tag,
    validate_folder_single_tag,
};
use super::types::{BatchOp, BatchResult, UpsertFileInput};
use super::{Database, join_root_rel, now_ts};
use crate::media::{extract_episode_num_in_folder, is_pure_episode_or_range_filename};
use anyhow::{Result, anyhow};
use rusqlite::{OptionalExtension, params};
use std::collections::{HashMap, HashSet};
use std::path::Path;

impl Database {
    pub fn ensure_folder(
        &self,
        root_id: i64,
        parent_id: Option<i64>,
        rel_path: &str,
        name: &str,
    ) -> Result<i64> {
        if let Some(id) = self
            .conn
            .query_row(
                "SELECT id FROM folders WHERE root_id = ?1 AND rel_path = ?2",
                params![root_id, rel_path],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
        {
            return Ok(id);
        }
        self.conn.execute(
            "INSERT INTO folders (root_id, parent_id, rel_path, name) VALUES (?1, ?2, ?3, ?4)",
            params![root_id, parent_id, rel_path, name],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Find folder by absolute path
    pub fn find_folder_by_abs_path(&self, abs_path: &str) -> Result<Option<i64>> {
        let roots = self.list_roots()?;
        let target = Path::new(abs_path);
        for r in roots {
            let root_p = Path::new(&r.path);
            if let Ok(rel) = target.strip_prefix(root_p) {
                let rel_str = crate::config::normalize_rel_path(rel);
                if let Some(id) = self
                    .conn
                    .query_row(
                        "SELECT id FROM folders WHERE root_id = ?1 AND rel_path = ?2",
                        params![r.id, rel_str],
                        |row| row.get::<_, i64>(0),
                    )
                    .optional()?
                {
                    return Ok(Some(id));
                }
            }
        }
        Ok(None)
    }

    pub fn set_folder_series(&self, folder_id: i64, is_series: bool) -> Result<()> {
        let updated = self.conn.execute(
            "UPDATE folders SET is_series = ?1, series_override = 1 WHERE id = ?2",
            params![if is_series { 1 } else { 0 }, folder_id],
        )?;
        if updated == 0 {
            return Err(anyhow!("Folder ID {} not found", folder_id));
        }
        Ok(())
    }

    pub fn set_children_series(&self, parent_folder_id: i64, is_series: bool) -> Result<usize> {
        let updated = self.conn.execute(
            "UPDATE folders SET is_series = ?1, series_override = 1 WHERE parent_id = ?2",
            params![if is_series { 1 } else { 0 }, parent_folder_id],
        )?;
        Ok(updated)
    }

    /// Automatically detect leaf series folders without overriding user-configured folders:
    /// - >=2 files where at least half have episodic numbering (leading, range, folder-prefixed, or trailing)
    /// - OR 1 file whose filename is purely an episode/range token (e.g. "6.mp4", "1~10.mp4", "1-4.mp4")
    pub fn auto_detect_series_folders(&self, root_id: Option<i64>) -> Result<usize> {
        let mut parent_set: HashSet<i64> = HashSet::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT DISTINCT parent_id FROM folders WHERE parent_id IS NOT NULL")?;
            let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
            for r in rows {
                parent_set.insert(r?);
            }
        }

        let mut folder_files: HashMap<i64, Vec<String>> = HashMap::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT folder_id, filename FROM files WHERE missing = 0")?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
            for r in rows {
                let (fid, fname) = r?;
                folder_files.entry(fid).or_default().push(fname);
            }
        }

        let candidates: Vec<(i64, String)> = match root_id {
            Some(rid) => {
                let mut stmt = self.conn.prepare(
                    "SELECT id, name FROM folders WHERE root_id = ?1 AND series_override = 0 AND rel_path != ''",
                )?;
                let rows = stmt.query_map(params![rid], |r| Ok((r.get(0)?, r.get(1)?)))?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            }
            None => {
                let mut stmt = self.conn.prepare(
                    "SELECT id, name FROM folders WHERE series_override = 0 AND rel_path != ''",
                )?;
                let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            }
        };

        let mut marked = 0usize;
        for (fid, folder_name) in candidates {
            let is_leaf = !parent_set.contains(&fid);
            let files = folder_files.get(&fid);
            let should_be_series = if let (true, Some(list)) = (is_leaf, files) {
                if list.len() >= 2 {
                    let episodic = list
                        .iter()
                        .filter(|name| {
                            extract_episode_num_in_folder(name, Some(&folder_name)).is_some()
                        })
                        .count();
                    episodic * 2 >= list.len()
                } else if list.len() == 1 {
                    is_pure_episode_or_range_filename(&list[0])
                } else {
                    false
                }
            } else {
                false
            };

            self.conn.execute(
                "UPDATE folders SET is_series = ?1 WHERE id = ?2",
                params![if should_be_series { 1 } else { 0 }, fid],
            )?;
            if should_be_series {
                marked += 1;
            }
        }
        Ok(marked)
    }

    /// Only called after a full, non-cancelled scan completes: mark unseen files in this root as missing
    pub fn mark_unseen_files_missing(&self, root_id: i64, seen_ids: &HashSet<i64>) -> Result<usize> {
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM files WHERE root_id = ?1 AND missing = 0")?;
        let existing_ids: Vec<i64> = stmt
            .query_map(params![root_id], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut marked = 0usize;
        for id in existing_ids {
            if !seen_ids.contains(&id) {
                self.conn
                    .execute("UPDATE files SET missing = 1 WHERE id = ?1", params![id])?;
                marked += 1;
            }
        }
        Ok(marked)
    }

    /// Check if an existing file is unchanged (matching size + mtime); if so restore missing=0 and return ID + fingerprints
    pub fn touch_unchanged_file(
        &self,
        root_id: i64,
        folder_id: i64,
        rel_path: &str,
        size: i64,
        mtime: i64,
    ) -> Result<Option<(i64, Option<String>, Option<String>)>> {
        let existing: Option<(i64, i64, i64, Option<String>, Option<String>)> = self
            .conn
            .query_row(
                "SELECT id, size, mtime, md5, quick_hash FROM files WHERE root_id = ?1 AND rel_path = ?2",
                params![root_id, rel_path],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;
        if let Some((id, old_size, old_mtime, old_md5, old_qhash)) = existing {
            if old_size == size && old_mtime == mtime {
                self.conn.execute(
                    "UPDATE files SET missing = 0, folder_id = ?1 WHERE id = ?2",
                    params![folder_id, id],
                )?;
                return Ok(Some((id, old_md5, old_qhash)));
            }
        }
        Ok(None)
    }

    /// If an existing record in the same root with the same quick_hash + size no longer exists at its old path,
    /// relocate it in place to preserve file ID, file-level tags, and thumbnails.
    /// Returns `(relocated_file_id, old_folder_id)`.
    pub fn try_relocate_by_quick_hash(
        &self,
        quick_hash: &str,
        size: i64,
        new_root_id: i64,
        new_folder_id: i64,
        new_rel_path: &str,
        new_filename: &str,
        new_ext: &str,
        new_mtime: i64,
        new_episode: Option<f64>,
    ) -> Result<Option<(i64, i64)>> {
        let mut stmt = self.conn.prepare(
            "SELECT f.id, f.folder_id, r.path, f.rel_path, f.filename, f.missing
             FROM files f
             JOIN roots r ON r.id = f.root_id
             WHERE f.root_id = ?1 AND f.size = ?2 AND f.quick_hash = ?3
             ORDER BY f.missing DESC, (f.filename = ?4) DESC",
        )?;
        let candidates: Vec<(i64, i64, String, String, String, i64)> = stmt
            .query_map(params![new_root_id, size, quick_hash, new_filename], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let mut chosen: Option<(i64, i64)> = None;
        for (id, old_folder_id, root_path, rel_path, _old_filename, missing) in candidates {
            if rel_path == new_rel_path {
                continue;
            }
            if missing != 0 || !join_root_rel(&root_path, &rel_path).exists() {
                chosen = Some((id, old_folder_id));
                break;
            }
        }

        if let Some((old_id, old_folder_id)) = chosen {
            let ts = now_ts();
            self.conn.execute(
                "UPDATE files
                 SET root_id = ?1, folder_id = ?2, rel_path = ?3, filename = ?4, ext = ?5,
                     mtime = ?6, episode_num = ?7, missing = 0, updated_at = ?8
                 WHERE id = ?9",
                params![
                    new_root_id,
                    new_folder_id,
                    new_rel_path,
                    new_filename,
                    new_ext,
                    new_mtime,
                    new_episode,
                    ts,
                    old_id
                ],
            )?;
            return Ok(Some((old_id, old_folder_id)));
        }
        Ok(None)
    }

    /// If an existing record in the same root with the same MD5 + size no longer exists at its old path,
    /// relocate it to preserve all tags. Returns `(relocated_file_id, old_folder_id)`.
    pub fn try_relocate_by_md5(
        &self,
        md5: &str,
        quick_hash: Option<&str>,
        size: i64,
        new_root_id: i64,
        new_folder_id: i64,
        new_rel_path: &str,
        new_filename: &str,
        new_ext: &str,
        new_mtime: i64,
        new_episode: Option<f64>,
    ) -> Result<Option<(i64, i64)>> {
        let mut stmt = self.conn.prepare(
            "SELECT f.id, f.folder_id, r.path, f.rel_path, f.missing
             FROM files f
             JOIN roots r ON r.id = f.root_id
             WHERE f.md5 = ?1 AND f.size = ?2 AND f.root_id = ?3
             ORDER BY f.missing DESC, (f.filename = ?4) DESC",
        )?;
        let candidates: Vec<(i64, i64, String, String, i64)> = stmt
            .query_map(params![md5, size, new_root_id, new_filename], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let mut chosen: Option<(i64, i64)> = None;
        for (id, old_folder_id, root_path, rel_path, missing) in candidates {
            if rel_path == new_rel_path {
                continue;
            }
            if missing != 0 || !join_root_rel(&root_path, &rel_path).exists() {
                chosen = Some((id, old_folder_id));
                break;
            }
        }

        if let Some((old_id, old_folder_id)) = chosen {
            let ts = now_ts();
            self.conn.execute(
                "UPDATE files
                 SET root_id = ?1, folder_id = ?2, rel_path = ?3, filename = ?4, ext = ?5,
                     mtime = ?6, quick_hash = COALESCE(?7, quick_hash),
                     episode_num = ?8, missing = 0, updated_at = ?9
                 WHERE id = ?10",
                params![
                    new_root_id,
                    new_folder_id,
                    new_rel_path,
                    new_filename,
                    new_ext,
                    new_mtime,
                    quick_hash,
                    new_episode,
                    ts,
                    old_id
                ],
            )?;
            return Ok(Some((old_id, old_folder_id)));
        }
        Ok(None)
    }

    /// When a folder was renamed/moved on disk (its old path no longer exists and all its relocated
    /// files moved into a single untagged destination folder), carry over its direct folder_tags
    /// and series flags before empty folders are pruned.
    pub fn migrate_relocated_folder_metadata(
        &self,
        root_id: i64,
        moved_folders: &HashMap<i64, HashSet<i64>>,
    ) -> Result<usize> {
        if moved_folders.is_empty() {
            return Ok(0);
        }
        let root_path: Option<String> = self
            .conn
            .query_row(
                "SELECT path FROM roots WHERE id = ?1",
                params![root_id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(root_path) = root_path else {
            return Ok(0);
        };

        let mut migrated = 0usize;
        let ts = now_ts();

        for (&old_fid, targets) in moved_folders {
            if targets.len() != 1 {
                continue;
            }
            let new_fid = *targets.iter().next().unwrap();
            if old_fid == new_fid {
                continue;
            }
            let old_info: Option<(String, i64, i64)> = self
                .conn
                .query_row(
                    "SELECT rel_path, is_series, series_override FROM folders WHERE id = ?1 AND root_id = ?2",
                    params![old_fid, root_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let Some((old_rel, old_is_series, old_series_override)) = old_info else {
                continue;
            };
            if old_rel.is_empty() || join_root_rel(&root_path, &old_rel).is_dir() {
                continue;
            }
            let active_in_old: i64 = self.conn.query_row(
                "SELECT COUNT(*) FROM files WHERE folder_id = ?1 AND missing = 0",
                params![old_fid],
                |r| r.get(0),
            )?;
            if active_in_old > 0 {
                continue;
            }
            let new_tag_count: i64 = self.conn.query_row(
                "SELECT COUNT(*) FROM folder_tags WHERE folder_id = ?1",
                params![new_fid],
                |r| r.get(0),
            )?;
            if new_tag_count > 0 {
                continue;
            }

            let mut stmt = self.conn.prepare(
                "SELECT tag_id, source FROM folder_tags WHERE folder_id = ?1",
            )?;
            let old_tags: Vec<(i64, String)> = stmt
                .query_map(params![old_fid], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            drop(stmt);

            let mut did_migrate = false;
            for (tid, src) in old_tags {
                self.conn.execute(
                    "INSERT OR IGNORE INTO folder_tags (folder_id, tag_id, source, created_at)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![new_fid, tid, src, ts],
                )?;
                did_migrate = true;
            }
            if old_series_override != 0 || old_is_series != 0 {
                self.conn.execute(
                    "UPDATE folders SET is_series = ?1, series_override = ?2 WHERE id = ?3",
                    params![old_is_series, old_series_override, new_fid],
                )?;
                did_migrate = true;
            }
            if did_migrate {
                migrated += 1;
            }
        }
        Ok(migrated)
    }

    pub fn upsert_file(&self, input: &UpsertFileInput) -> Result<i64> {
        let ts = now_ts();
        let existing_id: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM files WHERE root_id = ?1 AND rel_path = ?2",
                params![input.root_id, input.rel_path],
                |r| r.get(0),
            )
            .optional()?;

        if let Some(id) = existing_id {
            self.conn.execute(
                "UPDATE files
                 SET folder_id = ?1, filename = ?2, ext = ?3, media_type = ?4,
                     size = ?5, mtime = ?6, md5 = COALESCE(?7, md5),
                     quick_hash = COALESCE(?8, quick_hash),
                     width = ?9, height = ?10,
                     duration_sec = ?11, video_codec = ?12, audio_codec = ?13,
                     episode_num = ?14, missing = 0, updated_at = ?15
                 WHERE id = ?16",
                params![
                    input.folder_id,
                    input.filename,
                    input.ext,
                    input.media_type,
                    input.size,
                    input.mtime,
                    input.md5,
                    input.quick_hash,
                    input.width,
                    input.height,
                    input.duration_sec,
                    input.video_codec,
                    input.audio_codec,
                    input.episode_num,
                    ts,
                    id
                ],
            )?;
            Ok(id)
        } else {
            self.conn.execute(
                "INSERT INTO files (
                    root_id, folder_id, rel_path, filename, ext, media_type,
                    size, mtime, md5, quick_hash, width, height,
                    duration_sec, video_codec, audio_codec, episode_num,
                    missing, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, 0, ?17, ?17)",
                params![
                    input.root_id,
                    input.folder_id,
                    input.rel_path,
                    input.filename,
                    input.ext,
                    input.media_type,
                    input.size,
                    input.mtime,
                    input.md5,
                    input.quick_hash,
                    input.width,
                    input.height,
                    input.duration_sec,
                    input.video_codec,
                    input.audio_codec,
                    input.episode_num,
                    ts
                ],
            )?;
            Ok(self.conn.last_insert_rowid())
        }
    }

    pub fn update_file_md5(&self, file_id: i64, md5: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE files SET md5 = ?1, updated_at = ?2 WHERE id = ?3",
            params![md5, now_ts(), file_id],
        )?;
        Ok(())
    }

    pub fn update_file_quick_hash(&self, file_id: i64, quick_hash: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE files SET quick_hash = ?1, updated_at = ?2 WHERE id = ?3",
            params![quick_hash, now_ts(), file_id],
        )?;
        Ok(())
    }

    /// Prune folders that no longer exist on disk (and have no active files),
    /// plus empty non-series folders with no tags/children.
    pub fn prune_empty_folders(&self, root_id: i64) -> Result<usize> {
        let root_path: Option<String> = self
            .conn
            .query_row(
                "SELECT path FROM roots WHERE id = ?1",
                params![root_id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(root_path) = root_path else {
            return Ok(0);
        };

        let mut total_deleted = 0usize;

        // 1. Delete folders whose physical directory no longer exists on disk and hold no active files
        // Sort deepest-first so children are removed cleanly before parents
        let mut stmt = self.conn.prepare(
            "SELECT id, rel_path FROM folders
             WHERE root_id = ?1
               AND rel_path != ''
               AND id NOT IN (SELECT DISTINCT folder_id FROM files WHERE missing = 0)
             ORDER BY LENGTH(rel_path) DESC",
        )?;
        let candidates: Vec<(i64, String)> = stmt
            .query_map(params![root_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);

        for (fid, rel_path) in candidates {
            let abs = join_root_rel(&root_path, &rel_path);
            if !abs.is_dir() {
                let has_child: i64 = self.conn.query_row(
                    "SELECT COUNT(*) FROM folders WHERE parent_id = ?1",
                    params![fid],
                    |r| r.get(0),
                )?;
                if has_child == 0 {
                    total_deleted += self
                        .conn
                        .execute("DELETE FROM folders WHERE id = ?1", params![fid])?;
                }
            }
        }

        // 2. Also prune remaining empty non-series, untagged leaf folders
        loop {
            let deleted = self.conn.execute(
                "DELETE FROM folders
                 WHERE root_id = ?1
                   AND rel_path != ''
                   AND is_series = 0
                   AND id NOT IN (SELECT DISTINCT folder_id FROM files WHERE missing = 0)
                   AND id NOT IN (SELECT DISTINCT parent_id FROM folders WHERE parent_id IS NOT NULL)
                   AND id NOT IN (SELECT DISTINCT folder_id FROM folder_tags)",
                params![root_id],
            )?;
            total_deleted += deleted;
            if deleted == 0 {
                break;
            }
        }
        Ok(total_deleted)
    }

    /// Execute hundreds of file/folder tag & series updates inside a single SQLite transaction
    pub fn apply_batch(&mut self, batch: &BatchOp) -> Result<BatchResult> {
        let tx = self.conn.transaction()?;
        let ts = now_ts();
        let mut res = BatchResult::default();

        let ensure_tag_tx = |tx: &rusqlite::Transaction<'_>, dim: &str, name: &str| -> Result<i64> {
            if let Some(id) = tx
                .query_row(
                    "SELECT id FROM tags WHERE dimension = ?1 AND name = ?2",
                    params![dim, name],
                    |r| r.get::<_, i64>(0),
                )
                .optional()?
            {
                return Ok(id);
            }
            tx.execute(
                "INSERT INTO tags (dimension, name) VALUES (?1, ?2)",
                params![dim, name],
            )?;
            Ok(tx.last_insert_rowid())
        };

        let mut single_dims_cache: HashMap<i64, HashSet<String>> = HashMap::new();
        let get_single_dims = |tx: &rusqlite::Transaction<'_>,
                               cache: &mut HashMap<i64, HashSet<String>>,
                               root_id: i64|
         -> Result<HashSet<String>> {
            if let Some(dims) = cache.get(&root_id) {
                return Ok(dims.clone());
            }
            let dims = load_single_dims(tx, root_id)?;
            cache.insert(root_id, dims.clone());
            Ok(dims)
        };

        // Pass 1: apply series overrides and all removals first so replacements in the same batch succeed
        for op in &batch.folder_tags {
            if let Some(is_s) = op.is_series {
                tx.execute(
                    "UPDATE folders SET is_series = ?1, series_override = 1 WHERE id = ?2",
                    params![if is_s { 1 } else { 0 }, op.folder_id],
                )?;
            }
            for raw in &op.remove {
                let (dim, name) = parse_tag_spec(raw)?;
                tx.execute(
                    "DELETE FROM folder_tags
                     WHERE folder_id = ?1
                       AND tag_id IN (SELECT id FROM tags WHERE dimension = ?2 AND name = ?3)",
                    params![op.folder_id, dim, name],
                )?;
            }
        }

        for op in &batch.file_tags {
            for raw in &op.remove {
                let (dim, name) = parse_tag_spec(raw)?;
                tx.execute(
                    "DELETE FROM file_tags
                     WHERE file_id = ?1
                       AND tag_id IN (SELECT id FROM tags WHERE dimension = ?2 AND name = ?3)",
                    params![op.file_id, dim, name],
                )?;
            }
        }

        // Pass 2: validate single-value rules and apply all additions
        for op in &batch.folder_tags {
            if !op.add.is_empty() {
                let root_id: i64 = tx
                    .query_row(
                        "SELECT root_id FROM folders WHERE id = ?1",
                        params![op.folder_id],
                        |r| r.get(0),
                    )
                    .optional()?
                    .ok_or_else(|| anyhow!("Folder ID {} not found", op.folder_id))?;

                let mut parsed = Vec::with_capacity(op.add.len());
                for raw in &op.add {
                    parsed.push(parse_tag_spec(raw)?);
                }
                let single_dims = get_single_dims(&tx, &mut single_dims_cache, root_id)?;
                if !single_dims.is_empty() {
                    check_intra_list_single_conflicts(&parsed, &single_dims)?;
                    for (dim, name) in &parsed {
                        if single_dims.contains(dim) {
                            validate_folder_single_tag(&tx, op.folder_id, dim, name)?;
                        }
                    }
                }
                for (dim, name) in &parsed {
                    let tid = ensure_tag_tx(&tx, dim, name)?;
                    tx.execute(
                        "INSERT INTO folder_tags (folder_id, tag_id, source, created_at)
                         VALUES (?1, ?2, ?3, ?4)
                         ON CONFLICT(folder_id, tag_id) DO UPDATE SET
                           source = CASE WHEN folder_tags.source = 'manual' THEN 'manual' ELSE excluded.source END",
                        params![op.folder_id, tid, op.source, ts],
                    )?;
                }
            }
            res.folders_updated += 1;
        }

        for op in &batch.file_tags {
            if !op.add.is_empty() {
                let (root_id, folder_id): (i64, i64) = tx
                    .query_row(
                        "SELECT root_id, folder_id FROM files WHERE id = ?1",
                        params![op.file_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?
                    .ok_or_else(|| anyhow!("File ID {} not found", op.file_id))?;

                let mut parsed = Vec::with_capacity(op.add.len());
                for raw in &op.add {
                    parsed.push(parse_tag_spec(raw)?);
                }
                let single_dims = get_single_dims(&tx, &mut single_dims_cache, root_id)?;
                if !single_dims.is_empty() {
                    check_intra_list_single_conflicts(&parsed, &single_dims)?;
                    for (dim, name) in &parsed {
                        if single_dims.contains(dim) {
                            validate_file_single_tag(&tx, op.file_id, folder_id, dim, name)?;
                        }
                    }
                }
                for (dim, name) in &parsed {
                    let tid = ensure_tag_tx(&tx, dim, name)?;
                    tx.execute(
                        "INSERT INTO file_tags (file_id, tag_id, source, created_at)
                         VALUES (?1, ?2, ?3, ?4)
                         ON CONFLICT(file_id, tag_id) DO UPDATE SET
                           source = CASE WHEN file_tags.source = 'manual' THEN 'manual' ELSE excluded.source END",
                        params![op.file_id, tid, op.source, ts],
                    )?;
                }
            }
            res.files_updated += 1;
        }

        tx.execute(
            "DELETE FROM tags
             WHERE id NOT IN (SELECT DISTINCT tag_id FROM file_tags)
               AND id NOT IN (SELECT DISTINCT tag_id FROM folder_tags)",
            [],
        )?;
        tx.commit()?;
        Ok(res)
    }
}
