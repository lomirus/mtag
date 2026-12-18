use super::tags::{
    ASPECT_ID_LANDSCAPE, ASPECT_ID_PORTRAIT, ASPECT_ID_SQUARE, AUTO_ASPECT_DIM, format_tag_full,
};
use super::types::TagBadge;
use super::{Database, join_root_rel};
use crate::media::natural_cmp;
use anyhow::Result;
use rusqlite::{OptionalExtension, params};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(super) struct FolderAgg {
    pub file_count: i64,
    pub total_size: i64,
    pub total_duration_sec: f64,
    pub cover_file_id: Option<i64>,
}

pub(super) struct FolderRaw {
    pub id: i64,
    pub root_id: i64,
    pub parent_id: Option<i64>,
    pub rel_path: String,
    pub name: String,
    pub is_series: bool,
}

pub(super) struct FileRaw {
    pub id: i64,
    pub root_id: i64,
    pub folder_id: i64,
    pub rel_path: String,
    pub filename: String,
    pub ext: String,
    pub media_type: String,
    pub size: i64,
    pub mtime: i64,
    pub md5: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub duration_sec: Option<f64>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub episode_num: Option<f64>,
}

pub(super) struct QueryContext {
    pub root_paths: HashMap<i64, String>,
    pub root_names: HashMap<i64, String>,
    pub root_auto_aspect: HashMap<i64, bool>,
    pub root_dim_order: HashMap<i64, HashMap<String, usize>>,
    pub folders_map: HashMap<i64, FolderRaw>,
    pub tags_map: HashMap<i64, (String, String, String)>,
    pub full_to_tag_id: HashMap<String, i64>,
    pub folder_own_tags: HashMap<i64, Vec<(i64, String)>>,
    pub file_own_tags: HashMap<i64, Vec<(i64, String)>>,
    pub ancestors: HashMap<i64, Vec<i64>>,
    pub nearest_series: HashMap<i64, Option<i64>>,
}

pub(super) fn scan_existing_thumb_ids(thumbs_dir: &Path) -> HashSet<i64> {
    let mut set = HashSet::new();
    let Ok(rd) = std::fs::read_dir(thumbs_dir) else {
        return set;
    };
    for entry in rd.flatten() {
        let name = entry.file_name();
        if let Some(s) = name.to_str() {
            if let Some(stem) = s.strip_suffix(".jpg") {
                if let Ok(id) = stem.parse::<i64>() {
                    set.insert(id);
                }
            }
        }
    }
    set
}

impl QueryContext {
    /// Dimension sort key: built-in `@aspect` always first `(0, 0)`,
    /// followed by configured root order `(1, idx)`, then remaining dimensions `(2, 0)`.
    pub(super) fn dim_rank(&self, root_id: Option<i64>, dim: &str) -> (u8, usize) {
        if dim == AUTO_ASPECT_DIM {
            return (0, 0);
        }
        if let Some(rid) = root_id {
            if let Some(order_map) = self.root_dim_order.get(&rid) {
                if let Some(&idx) = order_map.get(dim) {
                    return (1, idx);
                }
            }
        }
        (2, 0)
    }

    pub(super) fn sort_badges(&self, root_id: Option<i64>, badges: &mut [TagBadge]) {
        badges.sort_by(|a, b| {
            self.dim_rank(root_id, &a.dimension)
                .cmp(&self.dim_rank(root_id, &b.dimension))
                .then_with(|| a.dimension.cmp(&b.dimension))
                .then_with(|| a.name.cmp(&b.name))
        });
    }

    pub(super) fn has_any_tag(&self, file_id: i64, folder_id: i64) -> bool {
        if let Some(own) = self.file_own_tags.get(&file_id) {
            if !own.is_empty() {
                return true;
            }
        }
        if let Some(chain) = self.ancestors.get(&folder_id) {
            for &anc in chain {
                if let Some(ftags) = self.folder_own_tags.get(&anc) {
                    if !ftags.is_empty() {
                        return true;
                    }
                }
            }
        }
        false
    }

    pub(super) fn collect_effective_tag_ids(
        &self,
        file_id: i64,
        folder_id: i64,
        out: &mut HashSet<i64>,
    ) {
        out.clear();
        if let Some(own) = self.file_own_tags.get(&file_id) {
            for &(tid, _) in own {
                out.insert(tid);
            }
        }
        if let Some(chain) = self.ancestors.get(&folder_id) {
            for &anc in chain {
                if let Some(ftags) = self.folder_own_tags.get(&anc) {
                    for &(tid, _) in ftags {
                        out.insert(tid);
                    }
                }
            }
        }
    }

    pub(super) fn build_folder_badges(&self, folder_id: i64) -> Vec<TagBadge> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        if let Some(own) = self.folder_own_tags.get(&folder_id) {
            for (tid, src) in own {
                if seen.insert(*tid) {
                    if let Some((dim, name, full)) = self.tags_map.get(tid) {
                        out.push(TagBadge {
                            id: *tid,
                            dimension: dim.clone(),
                            name: name.clone(),
                            full: full.clone(),
                            source: src.clone(),
                            inherited: false,
                            inherited_from_folder_id: None,
                            inherited_from_folder_name: None,
                        });
                    }
                }
            }
        }
        // Tags inherited from ancestor folders
        if let Some(chain) = self.ancestors.get(&folder_id) {
            for &anc in chain.iter().skip(1) {
                if let Some(ftags) = self.folder_own_tags.get(&anc) {
                    let anc_name = self.folders_map.get(&anc).map(|f| f.name.clone());
                    for (tid, src) in ftags {
                        if seen.insert(*tid) {
                            if let Some((dim, name, full)) = self.tags_map.get(tid) {
                                out.push(TagBadge {
                                    id: *tid,
                                    dimension: dim.clone(),
                                    name: name.clone(),
                                    full: full.clone(),
                                    source: src.clone(),
                                    inherited: true,
                                    inherited_from_folder_id: Some(anc),
                                    inherited_from_folder_name: anc_name.clone(),
                                });
                            }
                        }
                    }
                }
            }
        }
        let root_id = self.folders_map.get(&folder_id).map(|f| f.root_id);
        self.sort_badges(root_id, &mut out);
        out
    }

    pub(super) fn build_file_badges(&self, file_id: i64, folder_id: i64) -> Vec<TagBadge> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        if let Some(own) = self.file_own_tags.get(&file_id) {
            for (tid, src) in own {
                if seen.insert(*tid) {
                    if let Some((dim, name, full)) = self.tags_map.get(tid) {
                        out.push(TagBadge {
                            id: *tid,
                            dimension: dim.clone(),
                            name: name.clone(),
                            full: full.clone(),
                            source: src.clone(),
                            inherited: false,
                            inherited_from_folder_id: None,
                            inherited_from_folder_name: None,
                        });
                    }
                }
            }
        }
        if let Some(chain) = self.ancestors.get(&folder_id) {
            for &anc in chain {
                if let Some(ftags) = self.folder_own_tags.get(&anc) {
                    let anc_name = self.folders_map.get(&anc).map(|f| f.name.clone());
                    for (tid, src) in ftags {
                        if seen.insert(*tid) {
                            if let Some((dim, name, full)) = self.tags_map.get(tid) {
                                out.push(TagBadge {
                                    id: *tid,
                                    dimension: dim.clone(),
                                    name: name.clone(),
                                    full: full.clone(),
                                    source: src.clone(),
                                    inherited: true,
                                    inherited_from_folder_id: Some(anc),
                                    inherited_from_folder_name: anc_name.clone(),
                                });
                            }
                        }
                    }
                }
            }
        }
        let root_id = self.folders_map.get(&folder_id).map(|f| f.root_id);
        self.sort_badges(root_id, &mut out);
        out
    }
}

impl Database {
    pub fn get_file_abs_path(&self, file_id: i64) -> Result<Option<PathBuf>> {
        let row: Option<(String, String)> = self
            .conn
            .query_row(
                "SELECT r.path, f.rel_path
                 FROM files f
                 JOIN roots r ON r.id = f.root_id
                 WHERE f.id = ?1",
                params![file_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(row.map(|(root, rel)| join_root_rel(&root, &rel)))
    }

    pub fn get_file_thumb_info(
        &self,
        file_id: i64,
    ) -> Result<Option<(PathBuf, String, Option<f64>)>> {
        let row: Option<(String, String, String, Option<f64>)> = self
            .conn
            .query_row(
                "SELECT r.path, f.rel_path, f.media_type, f.duration_sec
                 FROM files f
                 JOIN roots r ON r.id = f.root_id
                 WHERE f.id = ?1",
                params![file_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        Ok(row.map(|(root, rel, mt, dur)| (join_root_rel(&root, &rel), mt, dur)))
    }

    pub fn get_folder_abs_path(&self, folder_id: i64) -> Result<Option<PathBuf>> {
        let row: Option<(String, String)> = self
            .conn
            .query_row(
                "SELECT r.path, d.rel_path
                 FROM folders d
                 JOIN roots r ON r.id = d.root_id
                 WHERE d.id = ?1",
                params![folder_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(row.map(|(root, rel)| join_root_rel(&root, &rel)))
    }

    /// Load in-memory query indices scoped optionally to a single root_id
    pub(super) fn load_context(&self, root_id: Option<i64>) -> Result<QueryContext> {
        let mut root_paths: HashMap<i64, String> = HashMap::new();
        let mut root_names: HashMap<i64, String> = HashMap::new();
        let mut root_auto_aspect: HashMap<i64, bool> = HashMap::new();
        let mut root_dim_order: HashMap<i64, HashMap<String, usize>> = HashMap::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT id, path, name, auto_aspect, dim_order FROM roots")?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)? != 0,
                    r.get::<_, String>(4)?,
                ))
            })?;
            for row in rows {
                let (id, p, name, auto_aspect, dim_json) = row?;
                root_paths.insert(id, p);
                root_names.insert(id, name);
                root_auto_aspect.insert(id, auto_aspect);
                let order_vec: Vec<String> = serde_json::from_str(&dim_json).unwrap_or_default();
                let mut rank_map = HashMap::with_capacity(order_vec.len());
                for (idx, dim) in order_vec.into_iter().enumerate() {
                    rank_map.entry(dim).or_insert(idx);
                }
                root_dim_order.insert(id, rank_map);
            }
        }

        let mut folders_map: HashMap<i64, FolderRaw> = HashMap::new();
        {
            let map_folder = |r: &rusqlite::Row<'_>| -> rusqlite::Result<FolderRaw> {
                Ok(FolderRaw {
                    id: r.get(0)?,
                    root_id: r.get(1)?,
                    parent_id: r.get(2)?,
                    rel_path: r.get(3)?,
                    name: r.get(4)?,
                    is_series: r.get::<_, i64>(5)? != 0,
                })
            };
            if let Some(rid) = root_id {
                let mut stmt = self.conn.prepare(
                    "SELECT id, root_id, parent_id, rel_path, name, is_series FROM folders WHERE root_id = ?1",
                )?;
                for row in stmt.query_map(params![rid], map_folder)? {
                    let f = row?;
                    folders_map.insert(f.id, f);
                }
            } else {
                let mut stmt = self.conn.prepare(
                    "SELECT id, root_id, parent_id, rel_path, name, is_series FROM folders",
                )?;
                for row in stmt.query_map([], map_folder)? {
                    let f = row?;
                    folders_map.insert(f.id, f);
                }
            }
        }

        let mut tags_map: HashMap<i64, (String, String, String)> = HashMap::new();
        let mut full_to_tag_id: HashMap<String, i64> = HashMap::new();
        {
            let mut stmt = self.conn.prepare("SELECT id, dimension, name FROM tags")?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?;
            for row in rows {
                let (id, d, n) = row?;
                let full = format_tag_full(&d, &n);
                full_to_tag_id.insert(full.clone(), id);
                tags_map.insert(id, (d, n, full));
            }
        }
        full_to_tag_id.insert(
            format_tag_full(AUTO_ASPECT_DIM, "landscape"),
            ASPECT_ID_LANDSCAPE,
        );
        full_to_tag_id.insert(
            format_tag_full(AUTO_ASPECT_DIM, "portrait"),
            ASPECT_ID_PORTRAIT,
        );
        full_to_tag_id.insert(
            format_tag_full(AUTO_ASPECT_DIM, "square"),
            ASPECT_ID_SQUARE,
        );

        let mut folder_own_tags: HashMap<i64, Vec<(i64, String)>> = HashMap::new();
        {
            let map_ft = |r: &rusqlite::Row<'_>| -> rusqlite::Result<(i64, i64, String)> {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            };
            if let Some(rid) = root_id {
                let mut stmt = self.conn.prepare(
                    "SELECT ft.folder_id, ft.tag_id, ft.source
                     FROM folder_tags ft
                     JOIN folders d ON d.id = ft.folder_id
                     WHERE d.root_id = ?1",
                )?;
                for row in stmt.query_map(params![rid], map_ft)? {
                    let (fid, tid, src) = row?;
                    folder_own_tags.entry(fid).or_default().push((tid, src));
                }
            } else {
                let mut stmt = self
                    .conn
                    .prepare("SELECT folder_id, tag_id, source FROM folder_tags")?;
                for row in stmt.query_map([], map_ft)? {
                    let (fid, tid, src) = row?;
                    folder_own_tags.entry(fid).or_default().push((tid, src));
                }
            }
        }

        let mut file_own_tags: HashMap<i64, Vec<(i64, String)>> = HashMap::new();
        {
            let map_ft = |r: &rusqlite::Row<'_>| -> rusqlite::Result<(i64, i64, String)> {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            };
            if let Some(rid) = root_id {
                let mut stmt = self.conn.prepare(
                    "SELECT ft.file_id, ft.tag_id, ft.source
                     FROM file_tags ft
                     JOIN files f ON f.id = ft.file_id
                     WHERE f.root_id = ?1 AND f.missing = 0",
                )?;
                for row in stmt.query_map(params![rid], map_ft)? {
                    let (fid, tid, src) = row?;
                    file_own_tags.entry(fid).or_default().push((tid, src));
                }
            } else {
                let mut stmt = self
                    .conn
                    .prepare("SELECT file_id, tag_id, source FROM file_tags")?;
                for row in stmt.query_map([], map_ft)? {
                    let (fid, tid, src) = row?;
                    file_own_tags.entry(fid).or_default().push((tid, src));
                }
            }
        }

        // Precompute ancestor chains (including self) & nearest series folder per folder
        let mut ancestors: HashMap<i64, Vec<i64>> = HashMap::with_capacity(folders_map.len());
        let mut nearest_series: HashMap<i64, Option<i64>> =
            HashMap::with_capacity(folders_map.len());
        for &fid in folders_map.keys() {
            let mut chain = Vec::new();
            let mut series_hit = None;
            let mut cur = Some(fid);
            let mut guard = 0;
            while let Some(c) = cur {
                chain.push(c);
                if let Some(f) = folders_map.get(&c) {
                    if series_hit.is_none() && f.is_series {
                        series_hit = Some(c);
                    }
                    cur = f.parent_id;
                } else {
                    break;
                }
                guard += 1;
                if guard > 128 {
                    break;
                }
            }
            ancestors.insert(fid, chain);
            nearest_series.insert(fid, series_hit);
        }

        Ok(QueryContext {
            root_paths,
            root_names,
            root_auto_aspect,
            root_dim_order,
            folders_map,
            tags_map,
            full_to_tag_id,
            folder_own_tags,
            file_own_tags,
            ancestors,
            nearest_series,
        })
    }

    pub(super) fn compute_folder_aggregates(
        &self,
        ctx: &QueryContext,
        root_id: Option<i64>,
    ) -> Result<HashMap<i64, FolderAgg>> {
        let mut agg: HashMap<i64, FolderAgg> = HashMap::new();
        let map_row =
            |r: &rusqlite::Row<'_>| -> rusqlite::Result<(i64, i64, String, i64, Option<f64>, String)> {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            };
        let mut all_files: Vec<(i64, i64, String, i64, Option<f64>, String)> =
            if let Some(rid) = root_id {
                let mut stmt = self.conn.prepare(
                    "SELECT id, folder_id, media_type, size, duration_sec, filename
                     FROM files WHERE missing = 0 AND root_id = ?1",
                )?;
                stmt.query_map(params![rid], map_row)?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            } else {
                let mut stmt = self.conn.prepare(
                    "SELECT id, folder_id, media_type, size, duration_sec, filename
                     FROM files WHERE missing = 0",
                )?;
                stmt.query_map([], map_row)?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            };
        // Natural order so episode 1 is preferred as folder cover thumbnail
        all_files.sort_by(|a, b| natural_cmp(&a.5, &b.5));

        for (file_id, fid, media_type, size, dur, _) in all_files {
            let can_thumb = media_type == "video" || media_type == "image";
            if let Some(chain) = ctx.ancestors.get(&fid) {
                for &anc in chain {
                    let entry = agg.entry(anc).or_default();
                    entry.file_count += 1;
                    entry.total_size += size;
                    entry.total_duration_sec += dur.unwrap_or(0.0);
                    if can_thumb && entry.cover_file_id.is_none() {
                        entry.cover_file_id = Some(file_id);
                    }
                }
            }
        }
        Ok(agg)
    }
}
