use super::context::{FileRaw, FolderAgg, FolderRaw, QueryContext, scan_existing_thumb_ids};
use super::tags::{
    ASPECT_ID_LANDSCAPE, ASPECT_ID_PORTRAIT, ASPECT_ID_SQUARE, AUTO_ASPECT_DIM, aspect_info_by_id,
    derive_aspect, format_tag_full, normalize_filter_tag,
};
use super::types::{
    BrowseResult, FileEntry, FileFilter, FolderEntry, SeriesCard, StatsSummary, TagBadge,
    TagSummary,
};
use super::{Database, join_root_rel};
use crate::media::{extract_episode_num_in_folder, natural_cmp};
use anyhow::Result;
use rusqlite::{OptionalExtension, params};
use std::collections::{HashMap, HashSet};
use std::path::Path;

#[derive(Default)]
struct SeriesAccum {
    episode_count: usize,
    total_size: i64,
    total_duration_sec: f64,
    cover_choice: Option<(bool, String, i64)>,
    tag_ids: HashSet<i64>,
}

fn build_folder_entry(
    f: &FolderRaw,
    agg: &HashMap<i64, FolderAgg>,
    ctx: &QueryContext,
) -> FolderEntry {
    let a = agg.get(&f.id);
    FolderEntry {
        id: f.id,
        root_id: f.root_id,
        parent_id: f.parent_id,
        rel_path: f.rel_path.clone(),
        name: f.name.clone(),
        is_series: f.is_series,
        file_count: a.map(|x| x.file_count).unwrap_or(0),
        total_size: a.map(|x| x.total_size).unwrap_or(0),
        total_duration_sec: a.map(|x| x.total_duration_sec).unwrap_or(0.0),
        cover_file_id: a.and_then(|x| x.cover_file_id),
        tags: ctx.build_folder_badges(f.id),
    }
}

fn map_file_raw(r: &rusqlite::Row<'_>) -> rusqlite::Result<FileRaw> {
    Ok(FileRaw {
        id: r.get(0)?,
        root_id: r.get(1)?,
        folder_id: r.get(2)?,
        rel_path: r.get(3)?,
        filename: r.get(4)?,
        ext: r.get(5)?,
        media_type: r.get(6)?,
        size: r.get(7)?,
        mtime: r.get(8)?,
        md5: r.get(9)?,
        width: r.get(10)?,
        height: r.get(11)?,
        duration_sec: r.get(12)?,
        video_codec: r.get(13)?,
        audio_codec: r.get(14)?,
        episode_num: r.get(15)?,
    })
}

fn series_sort_meta<'a>(
    folder_id: i64,
    ctx: &'a QueryContext,
) -> Option<(i64, &'a str, &'a str)> {
    let sfid = ctx.nearest_series.get(&folder_id).copied().flatten()?;
    let sf = ctx.folders_map.get(&sfid)?;
    Some((sf.id, sf.name.as_str(), sf.rel_path.as_str()))
}

fn compare_name_primary_group(
    sa: Option<(i64, &str, &str)>,
    a: &FileRaw,
    sb: Option<(i64, &str, &str)>,
    b: &FileRaw,
) -> std::cmp::Ordering {
    let pa = sa.map(|s| s.1).unwrap_or(a.filename.as_str());
    let pb = sb.map(|s| s.1).unwrap_or(b.filename.as_str());
    natural_cmp(pa, pb)
        .then_with(|| sa.is_none().cmp(&sb.is_none()))
        .then_with(|| match (sa, sb) {
            (Some(sa), Some(sb)) if sa.0 != sb.0 => {
                natural_cmp(sa.2, sb.2).then_with(|| sa.0.cmp(&sb.0))
            }
            _ => std::cmp::Ordering::Equal,
        })
}

fn sort_raw_files(
    mut raw_standalone: Vec<FileRaw>,
    sort_key: &str,
    desc: bool,
    ctx: &QueryContext,
) -> Vec<FileRaw> {
    match sort_key {
        "mtime" => raw_standalone.sort_by(|a, b| {
            let ord = a.mtime.cmp(&b.mtime);
            if desc { ord.reverse() } else { ord }
        }),
        "size" => raw_standalone.sort_by(|a, b| {
            let ord = a.size.cmp(&b.size);
            if desc { ord.reverse() } else { ord }
        }),
        "duration" => raw_standalone.sort_by(|a, b| {
            let ord = a
                .duration_sec
                .unwrap_or(0.0)
                .partial_cmp(&b.duration_sec.unwrap_or(0.0))
                .unwrap_or(std::cmp::Ordering::Equal);
            if desc { ord.reverse() } else { ord }
        }),
        "resolution" => raw_standalone.sort_by(|a, b| {
            let pa = a.width.unwrap_or(0) * a.height.unwrap_or(0);
            let pb = b.width.unwrap_or(0) * b.height.unwrap_or(0);
            let ord = pa
                .cmp(&pb)
                .then_with(|| natural_cmp(&a.filename, &b.filename));
            if desc { ord.reverse() } else { ord }
        }),
        "name" => {
            let mut keyed: Vec<(Option<(i64, &str, &str)>, FileRaw)> = raw_standalone
                .into_iter()
                .map(|f| (series_sort_meta(f.folder_id, ctx), f))
                .collect();
            keyed.sort_by(|(sa, a), (sb, b)| {
                let ord = compare_name_primary_group(*sa, a, *sb, b)
                    .then_with(|| natural_cmp(&a.filename, &b.filename))
                    .then_with(|| natural_cmp(&a.rel_path, &b.rel_path))
                    .then_with(|| a.id.cmp(&b.id));
                if desc { ord.reverse() } else { ord }
            });
            raw_standalone = keyed.into_iter().map(|(_, f)| f).collect();
        }
        _ => {
            // Precompute series metadata and episode_num once per file instead of inside comparator
            let mut keyed: Vec<(Option<(i64, &str, &str)>, Option<f64>, FileRaw)> = raw_standalone
                .into_iter()
                .map(|f| {
                    let series = series_sort_meta(f.folder_id, ctx);
                    let ep = if series.is_some() {
                        let folder_name = ctx
                            .folders_map
                            .get(&f.folder_id)
                            .map(|d| d.name.as_str());
                        extract_episode_num_in_folder(&f.filename, folder_name)
                            .or(f.episode_num)
                            .filter(|v| v.is_finite())
                    } else {
                        None
                    };
                    (series, ep, f)
                })
                .collect();
            keyed.sort_by(|(sa, ea, a), (sb, eb, b)| {
                let ord = compare_name_primary_group(*sa, a, *sb, b)
                    .then_with(|| match (ea, eb) {
                        (Some(va), Some(vb)) => va
                            .partial_cmp(vb)
                            .unwrap_or(std::cmp::Ordering::Equal)
                            .then_with(|| natural_cmp(&a.filename, &b.filename)),
                        (Some(_), None) => std::cmp::Ordering::Less,
                        (None, Some(_)) => std::cmp::Ordering::Greater,
                        (None, None) => natural_cmp(&a.filename, &b.filename),
                    })
                    .then_with(|| natural_cmp(&a.rel_path, &b.rel_path))
                    .then_with(|| a.id.cmp(&b.id));
                if desc { ord.reverse() } else { ord }
            });
            raw_standalone = keyed.into_iter().map(|(_, _, f)| f).collect();
        }
    }
    raw_standalone
}

impl Database {
    pub fn list_folder_tree(&self, root_id: Option<i64>) -> Result<Vec<FolderEntry>> {
        let ctx = self.load_context(root_id)?;
        let agg = self.compute_folder_aggregates(&ctx, root_id)?;

        let mut list: Vec<FolderEntry> = ctx
            .folders_map
            .values()
            .filter(|f| root_id.map_or(true, |rid| f.root_id == rid))
            .map(|f| build_folder_entry(f, &agg, &ctx))
            .collect();
        list.sort_by(|a, b| {
            a.root_id
                .cmp(&b.root_id)
                .then_with(|| natural_cmp(&a.rel_path, &b.rel_path))
        });
        Ok(list)
    }

    pub fn list_tags_with_counts(&self, root_id: Option<i64>) -> Result<Vec<TagSummary>> {
        let ctx = self.load_context(root_id)?;
        let mut counts: HashMap<i64, usize> = HashMap::new();
        let mut used_in_root: HashSet<i64> = HashSet::new();
        let mut tag_buf: HashSet<i64> = HashSet::with_capacity(16);

        let mut process_row = |file_id: i64,
                               f_root_id: i64,
                               folder_id: i64,
                               width: Option<i64>,
                               height: Option<i64>| {
            ctx.collect_effective_tag_ids(file_id, folder_id, &mut tag_buf);
            for &tid in &tag_buf {
                *counts.entry(tid).or_default() += 1;
                used_in_root.insert(tid);
            }
            if ctx.root_auto_aspect.get(&f_root_id).copied().unwrap_or(false) {
                if let Some((aid, _)) = derive_aspect(width, height) {
                    *counts.entry(aid).or_default() += 1;
                    used_in_root.insert(aid);
                }
            }
        };

        let map_row = |r: &rusqlite::Row<'_>| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, Option<i64>>(3)?,
                r.get::<_, Option<i64>>(4)?,
            ))
        };

        if let Some(rid) = root_id {
            let mut stmt = self.conn.prepare(
                "SELECT id, root_id, folder_id, width, height FROM files WHERE missing = 0 AND root_id = ?1",
            )?;
            for row in stmt.query_map(params![rid], map_row)? {
                let (file_id, f_root_id, folder_id, width, height) = row?;
                process_row(file_id, f_root_id, folder_id, width, height);
            }
        } else {
            let mut stmt = self.conn.prepare(
                "SELECT id, root_id, folder_id, width, height FROM files WHERE missing = 0",
            )?;
            for row in stmt.query_map([], map_row)? {
                let (file_id, f_root_id, folder_id, width, height) = row?;
                process_row(file_id, f_root_id, folder_id, width, height);
            }
        }

        // Also include tags attached directly to folders in this root (e.g. an empty folder just tagged)
        if let Some(rid) = root_id {
            for (fid, own_tags) in &ctx.folder_own_tags {
                if ctx.folders_map.get(fid).map(|f| f.root_id) == Some(rid) {
                    for &(tid, _) in own_tags {
                        used_in_root.insert(tid);
                    }
                }
            }
        }

        let mut out: Vec<TagSummary> = ctx
            .tags_map
            .iter()
            .filter(|(id, _)| root_id.is_none() || used_in_root.contains(*id))
            .map(|(&id, (dim, name, full))| TagSummary {
                id,
                dimension: dim.clone(),
                name: name.clone(),
                full: full.clone(),
                file_count: *counts.get(&id).unwrap_or(&0),
            })
            .collect();

        for aid in [ASPECT_ID_LANDSCAPE, ASPECT_ID_PORTRAIT, ASPECT_ID_SQUARE] {
            if let Some(&cnt) = counts.get(&aid) {
                if cnt > 0 {
                    if let Some(name) = aspect_info_by_id(aid) {
                        out.push(TagSummary {
                            id: aid,
                            dimension: AUTO_ASPECT_DIM.to_string(),
                            name: name.to_string(),
                            full: format_tag_full(AUTO_ASPECT_DIM, name),
                            file_count: cnt,
                        });
                    }
                }
            }
        }

        out.sort_by(|a, b| {
            ctx.dim_rank(root_id, &a.dimension)
                .cmp(&ctx.dim_rank(root_id, &b.dimension))
                .then_with(|| a.dimension.cmp(&b.dimension))
                .then_with(|| b.file_count.cmp(&a.file_count))
                .then_with(|| a.name.cmp(&b.name))
        });
        Ok(out)
    }

    pub fn browse(&self, filter: &FileFilter, thumbs_dir: &Path) -> Result<BrowseResult> {
        let ctx = self.load_context(filter.root_id)?;

        // Compute folder subtree set (always recursive for dynamic facet aggregation)
        let subtree_folders: Option<HashSet<i64>> = filter.folder_id.map(|target_fid| {
            ctx.ancestors
                .iter()
                .filter(|(_, chain)| chain.contains(&target_fid))
                .map(|(&fid, _)| fid)
                .collect()
        });

        let auto_aspect_active = match filter.root_id {
            Some(rid) => ctx.root_auto_aspect.get(&rid).copied().unwrap_or(false),
            None => ctx.root_auto_aspect.values().any(|&v| v),
        };

        // Parse tag filters into normalized "dimension:name" and resolve directly to integer tag IDs
        let required_tags: Vec<String> = filter
            .tags_all
            .iter()
            .filter_map(|t| normalize_filter_tag(t, auto_aspect_active))
            .collect();
        let excluded_tags: HashSet<String> = filter
            .tags_exclude
            .iter()
            .filter_map(|t| normalize_filter_tag(t, auto_aspect_active))
            .collect();

        let mut required_tag_ids: Vec<i64> = Vec::with_capacity(required_tags.len());
        let mut impossible_required = false;
        for req in &required_tags {
            if let Some(&tid) = ctx.full_to_tag_id.get(req) {
                required_tag_ids.push(tid);
            } else {
                impossible_required = true;
                break;
            }
        }
        let excluded_tag_ids: Vec<i64> = excluded_tags
            .iter()
            .filter_map(|ex| ctx.full_to_tag_id.get(ex).copied())
            .collect();

        // Normalize dimension filters (supports @aspect / aspect / 画幅 / 畫幅 aliases)
        let normalize_dim = |raw: &str| -> Option<String> {
            let d = raw.trim();
            if d.is_empty() {
                return None;
            }
            let dl = d.to_ascii_lowercase();
            if dl == AUTO_ASPECT_DIM
                || (auto_aspect_active && matches!(dl.as_str(), "aspect" | "画幅" | "畫幅"))
            {
                Some(AUTO_ASPECT_DIM.to_string())
            } else {
                Some(d.to_string())
            }
        };

        let has_dim_names: Vec<String> = {
            let mut seen = HashSet::new();
            let mut out = Vec::new();
            for raw in &filter.has_dims {
                if let Some(d) = normalize_dim(raw) {
                    if seen.insert(d.clone()) {
                        out.push(d);
                    }
                }
            }
            out
        };
        let mut required_dim_tag_sets: Vec<HashSet<i64>> = Vec::with_capacity(has_dim_names.len());
        if !impossible_required && !has_dim_names.is_empty() {
            for target_dim in &has_dim_names {
                let mut ids = HashSet::new();
                if target_dim == AUTO_ASPECT_DIM {
                    ids.insert(ASPECT_ID_LANDSCAPE);
                    ids.insert(ASPECT_ID_PORTRAIT);
                    ids.insert(ASPECT_ID_SQUARE);
                } else {
                    for (&tid, (dim, _, _)) in &ctx.tags_map {
                        if dim == target_dim {
                            ids.insert(tid);
                        }
                    }
                }
                if ids.is_empty() {
                    impossible_required = true;
                    break;
                }
                required_dim_tag_sets.push(ids);
            }
        }

        let missing_dim_names: HashSet<String> = filter
            .missing_dims
            .iter()
            .filter_map(|d| normalize_dim(d))
            .collect();
        let mut excluded_dim_tag_ids: HashSet<i64> = HashSet::new();
        if !missing_dim_names.is_empty() {
            for (&tid, (dim, _, _)) in &ctx.tags_map {
                if missing_dim_names.contains(dim) {
                    excluded_dim_tag_ids.insert(tid);
                }
            }
            if missing_dim_names.contains(AUTO_ASPECT_DIM) {
                excluded_dim_tag_ids.insert(ASPECT_ID_LANDSCAPE);
                excluded_dim_tag_ids.insert(ASPECT_ID_PORTRAIT);
                excluded_dim_tag_ids.insert(ASPECT_ID_SQUARE);
            }
        }

        let query_lower = filter
            .query
            .as_deref()
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty());

        let min_dur = filter
            .min_duration_sec
            .filter(|v| v.is_finite() && *v >= 0.0);
        let max_dur = filter
            .max_duration_sec
            .filter(|v| v.is_finite() && *v >= 0.0);
        let has_duration_filter = min_dur.is_some() || max_dur.is_some();
        if let (Some(mn), Some(mx)) = (min_dur, max_dur) {
            if mn > mx {
                impossible_required = true;
            }
        }
        let matches_duration = |dur: Option<f64>| -> bool {
            if !has_duration_filter {
                return true;
            }
            let Some(d) = dur.filter(|v| v.is_finite() && *v > 0.0) else {
                return false;
            };
            if let Some(min) = min_dur {
                if d < min {
                    return false;
                }
            }
            if let Some(max) = max_dur {
                if d > max {
                    return false;
                }
            }
            true
        };

        let current_in_series = filter
            .folder_id
            .and_then(|fid| ctx.nearest_series.get(&fid).copied().flatten())
            .is_some();
        let do_collapse = filter.collapse_series && !current_in_series;

        let thumb_ids = scan_existing_thumb_ids(thumbs_dir);

        let mut raw_standalone: Vec<FileRaw> = Vec::new();
        let mut series_accums: HashMap<i64, SeriesAccum> = HashMap::new();
        let mut facet_counts: HashMap<i64, usize> = HashMap::new();
        let mut tag_buf: HashSet<i64> = HashSet::with_capacity(16);
        let mut duration_min_sec: Option<f64> = None;
        let mut duration_max_sec: Option<f64> = None;
        let mut record_duration_bound = |dur: f64| {
            if dur.is_finite() && dur > 0.0 {
                duration_min_sec = Some(match duration_min_sec {
                    Some(cur) => cur.min(dur),
                    None => dur,
                });
                duration_max_sec = Some(match duration_max_sec {
                    Some(cur) => cur.max(dur),
                    None => dur,
                });
            }
        };

        let mut accept_file = |f: FileRaw, collapsed_series_id: Option<i64>, tags: &[i64]| {
            for &tid in tags {
                *facet_counts.entry(tid).or_default() += 1;
            }

            if let Some(target_fid) = filter.folder_id {
                if !filter.recursive && f.folder_id != target_fid {
                    return;
                }
            }

            if let Some(sfid) = collapsed_series_id {
                let has_thumb = thumb_ids.contains(&f.id);
                let acc = series_accums.entry(sfid).or_default();
                acc.episode_count += 1;
                acc.total_size += f.size;
                acc.total_duration_sec += f.duration_sec.unwrap_or(0.0);
                let replace_cover = match &acc.cover_choice {
                    None => true,
                    Some((best_has_thumb, best_name, _)) => {
                        (has_thumb && !*best_has_thumb)
                            || (has_thumb == *best_has_thumb
                                && natural_cmp(&f.filename, best_name)
                                    == std::cmp::Ordering::Less)
                    }
                };
                if replace_cover {
                    acc.cover_choice = Some((has_thumb, f.filename, f.id));
                }
                for &tid in tags {
                    if tid > 0 {
                        acc.tag_ids.insert(tid);
                    }
                }
                return;
            }

            raw_standalone.push(f);
        };

        if !impossible_required {
            let all_rows: Vec<FileRaw> = if let Some(rid) = filter.root_id {
                let mut stmt = self.conn.prepare(
                    "SELECT id, root_id, folder_id, rel_path, filename, ext, media_type,
                            size, mtime, md5, width, height, duration_sec,
                            video_codec, audio_codec, episode_num
                     FROM files
                     WHERE missing = 0 AND root_id = ?1",
                )?;
                stmt.query_map(params![rid], map_file_raw)?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            } else {
                let mut stmt = self.conn.prepare(
                    "SELECT id, root_id, folder_id, rel_path, filename, ext, media_type,
                            size, mtime, md5, width, height, duration_sec,
                            video_codec, audio_codec, episode_num
                     FROM files
                     WHERE missing = 0",
                )?;
                stmt.query_map([], map_file_raw)?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            };

            let mut series_duration_candidates: Vec<(FileRaw, i64, Vec<i64>)> = Vec::new();
            let mut series_duration_totals: HashMap<i64, f64> = HashMap::new();
            let mut visible_series_ids: HashSet<i64> = HashSet::new();
            let mut tag_vec_buf: Vec<i64> = Vec::with_capacity(16);

            for f in all_rows {
                if let Some(ref set) = subtree_folders {
                    if !set.contains(&f.folder_id) {
                        continue;
                    }
                }

                ctx.collect_effective_tag_ids(f.id, f.folder_id, &mut tag_buf);
                if filter.untagged_only && !tag_buf.is_empty() {
                    continue;
                }

                let virtual_aspect = if ctx
                    .root_auto_aspect
                    .get(&f.root_id)
                    .copied()
                    .unwrap_or(false)
                {
                    derive_aspect(f.width, f.height)
                } else {
                    None
                };
                if let Some((aid, _)) = virtual_aspect {
                    tag_buf.insert(aid);
                }

                if !required_tag_ids.is_empty()
                    && !required_tag_ids.iter().all(|req| tag_buf.contains(req))
                {
                    continue;
                }
                if !required_dim_tag_sets.is_empty()
                    && !required_dim_tag_sets
                        .iter()
                        .all(|set| tag_buf.iter().any(|tid| set.contains(tid)))
                {
                    continue;
                }
                if !excluded_tag_ids.is_empty()
                    && excluded_tag_ids.iter().any(|ex| tag_buf.contains(ex))
                {
                    continue;
                }
                if !excluded_dim_tag_ids.is_empty()
                    && tag_buf.iter().any(|tid| excluded_dim_tag_ids.contains(tid))
                {
                    continue;
                }

                if let Some(ref q) = query_lower {
                    let in_name = f.filename.to_lowercase().contains(q);
                    let in_path = !in_name && f.rel_path.to_lowercase().contains(q);
                    let in_tag = !in_name
                        && !in_path
                        && tag_buf.iter().any(|&tid| {
                            if let Some((_, _, full)) = ctx.tags_map.get(&tid) {
                                full.to_lowercase().contains(q)
                            } else if let Some(aname) = aspect_info_by_id(tid) {
                                format_tag_full(AUTO_ASPECT_DIM, aname)
                                    .to_lowercase()
                                    .contains(q)
                            } else {
                                false
                            }
                        });
                    if !in_name && !in_path && !in_tag {
                        continue;
                    }
                }

                let visible_in_view = match filter.folder_id {
                    Some(target_fid) => filter.recursive || f.folder_id == target_fid,
                    None => true,
                };
                let collapsed_series_id = if do_collapse {
                    ctx.nearest_series.get(&f.folder_id).copied().flatten()
                } else {
                    None
                };

                if let Some(sfid) = collapsed_series_id {
                    if let Some(d) = f.duration_sec.filter(|v| v.is_finite() && *v > 0.0) {
                        *series_duration_totals.entry(sfid).or_default() += d;
                    }
                    if visible_in_view {
                        visible_series_ids.insert(sfid);
                    }
                    if has_duration_filter {
                        series_duration_candidates.push((f, sfid, tag_buf.iter().copied().collect()));
                    } else {
                        tag_vec_buf.clear();
                        tag_vec_buf.extend(tag_buf.iter().copied());
                        accept_file(f, Some(sfid), &tag_vec_buf);
                    }
                } else {
                    if visible_in_view {
                        if let Some(d) = f.duration_sec {
                            record_duration_bound(d);
                        }
                    }
                    if matches_duration(f.duration_sec) {
                        tag_vec_buf.clear();
                        tag_vec_buf.extend(tag_buf.iter().copied());
                        accept_file(f, None, &tag_vec_buf);
                    }
                }
            }

            for sfid in visible_series_ids {
                if let Some(&tot) = series_duration_totals.get(&sfid) {
                    record_duration_bound(tot);
                }
            }

            if has_duration_filter {
                for (f, sfid, tags) in series_duration_candidates {
                    if matches_duration(series_duration_totals.get(&sfid).copied()) {
                        accept_file(f, Some(sfid), &tags);
                    }
                }
            }
        }

        let sort_key = filter.sort_by.as_deref().unwrap_or("episode");
        let desc = match filter.sort_dir.as_deref() {
            Some("desc") => true,
            Some("asc") => false,
            _ => matches!(sort_key, "mtime" | "size" | "duration" | "resolution"),
        };

        raw_standalone = sort_raw_files(raw_standalone, sort_key, desc, &ctx);

        let total_files = raw_standalone.len();
        let take_n = filter.limit.unwrap_or(total_files);
        let files: Vec<FileEntry> = raw_standalone
            .into_iter()
            .take(take_n)
            .map(|f| {
                let root_path = ctx
                    .root_paths
                    .get(&f.root_id)
                    .map(|s| s.as_str())
                    .unwrap_or("");
                let abs_path = join_root_rel(root_path, &f.rel_path)
                    .to_string_lossy()
                    .to_string();
                let has_thumb = thumb_ids.contains(&f.id);
                let folder_name = ctx
                    .folders_map
                    .get(&f.folder_id)
                    .map(|d| d.name.clone())
                    .unwrap_or_default();
                let series_folder_id = ctx.nearest_series.get(&f.folder_id).copied().flatten();
                let series_name = series_folder_id
                    .and_then(|sfid| ctx.folders_map.get(&sfid))
                    .map(|d| d.name.clone());
                let tags = ctx.build_file_badges(f.id, f.folder_id);
                FileEntry {
                    id: f.id,
                    root_id: f.root_id,
                    folder_id: f.folder_id,
                    folder_name,
                    series_folder_id,
                    series_name,
                    rel_path: f.rel_path,
                    abs_path,
                    filename: f.filename,
                    ext: f.ext,
                    media_type: f.media_type,
                    size: f.size,
                    mtime: f.mtime,
                    md5: f.md5,
                    width: f.width,
                    height: f.height,
                    duration_sec: f.duration_sec,
                    video_codec: f.video_codec,
                    audio_codec: f.audio_codec,
                    episode_num: f.episode_num,
                    has_thumb,
                    tags,
                }
            })
            .collect();

        // Build collapsed series cards from lightweight accumulators
        let mut series_cards: Vec<SeriesCard> = Vec::with_capacity(series_accums.len());
        if do_collapse {
            for (sfid, acc) in series_accums {
                if let Some(folder) = ctx.folders_map.get(&sfid) {
                    let cover_file_id = acc.cover_choice.map(|(_, _, id)| id);
                    let mut combined_tags = ctx.build_folder_badges(folder.id);
                    let mut seen: HashSet<i64> = combined_tags.iter().map(|b| b.id).collect();
                    for tid in acc.tag_ids {
                        if seen.insert(tid) {
                            if let Some((dim, name, full)) = ctx.tags_map.get(&tid) {
                                combined_tags.push(TagBadge {
                                    id: tid,
                                    dimension: dim.clone(),
                                    name: name.clone(),
                                    full: full.clone(),
                                    source: "manual".to_string(),
                                    inherited: false,
                                    inherited_from_folder_id: None,
                                    inherited_from_folder_name: None,
                                });
                            }
                        }
                    }
                    ctx.sort_badges(Some(folder.root_id), &mut combined_tags);
                    series_cards.push(SeriesCard {
                        folder_id: folder.id,
                        root_id: folder.root_id,
                        name: folder.name.clone(),
                        rel_path: folder.rel_path.clone(),
                        episode_count: acc.episode_count,
                        total_size: acc.total_size,
                        total_duration_sec: acc.total_duration_sec,
                        cover_file_id,
                        tags: combined_tags,
                    });
                }
            }
            series_cards.sort_by(|a, b| {
                let ord = match sort_key {
                    "size" => a.total_size.cmp(&b.total_size),
                    "duration" => a
                        .total_duration_sec
                        .partial_cmp(&b.total_duration_sec)
                        .unwrap_or(std::cmp::Ordering::Equal),
                    _ => natural_cmp(&a.name, &b.name)
                        .then_with(|| natural_cmp(&a.rel_path, &b.rel_path))
                        .then_with(|| a.folder_id.cmp(&b.folder_id)),
                };
                if desc { ord.reverse() } else { ord }
            });
        }

        // Only compute folder aggregates when browsing inside a specific folder
        let folder_agg = if filter.folder_id.is_some() {
            self.compute_folder_aggregates(&ctx, filter.root_id)?
        } else {
            HashMap::new()
        };

        let current_folder = filter
            .folder_id
            .and_then(|fid| ctx.folders_map.get(&fid))
            .map(|f| build_folder_entry(f, &folder_agg, &ctx));

        let mut breadcrumbs = Vec::new();
        if let Some(fid) = filter.folder_id {
            if let Some(chain) = ctx.ancestors.get(&fid) {
                for &anc in chain.iter().rev() {
                    if let Some(f) = ctx.folders_map.get(&anc) {
                        breadcrumbs.push(build_folder_entry(f, &folder_agg, &ctx));
                    }
                }
            }
        }

        let has_active_filter = query_lower.is_some()
            || !required_tags.is_empty()
            || !excluded_tags.is_empty()
            || !has_dim_names.is_empty()
            || !missing_dim_names.is_empty()
            || filter.untagged_only
            || has_duration_filter;

        let mut subfolders = Vec::new();
        if !filter.recursive && !has_active_filter {
            if let Some(fid) = filter.folder_id {
                for f in ctx.folders_map.values() {
                    if f.parent_id == Some(fid) {
                        subfolders.push(build_folder_entry(f, &folder_agg, &ctx));
                    }
                }
                subfolders.sort_by(|a, b| {
                    let ord = match sort_key {
                        "size" => a.total_size.cmp(&b.total_size),
                        "duration" => a
                            .total_duration_sec
                            .partial_cmp(&b.total_duration_sec)
                            .unwrap_or(std::cmp::Ordering::Equal),
                        _ => natural_cmp(&a.name, &b.name),
                    };
                    if desc { ord.reverse() } else { ord }
                });
            }
        }

        // Build dynamic facets
        let mut active_filter_tags: HashSet<&str> = HashSet::new();
        for req in &required_tags {
            active_filter_tags.insert(req.as_str());
        }
        for ex in &excluded_tags {
            active_filter_tags.insert(ex.as_str());
        }

        let mut empty_folder_tag_ids: HashSet<i64> = HashSet::new();
        if !has_active_filter {
            for (fid, own_tags) in &ctx.folder_own_tags {
                let in_scope = match (&subtree_folders, filter.root_id) {
                    (Some(set), _) => set.contains(fid),
                    (None, Some(rid)) => ctx.folders_map.get(fid).map(|f| f.root_id) == Some(rid),
                    (None, None) => true,
                };
                if in_scope {
                    for &(tid, _) in own_tags {
                        empty_folder_tag_ids.insert(tid);
                    }
                }
            }
        }

        let mut facets: Vec<TagSummary> = ctx
            .tags_map
            .iter()
            .filter_map(|(&id, (dim, name, full))| {
                let count = *facet_counts.get(&id).unwrap_or(&0);
                if count > 0
                    || active_filter_tags.contains(full.as_str())
                    || empty_folder_tag_ids.contains(&id)
                {
                    Some(TagSummary {
                        id,
                        dimension: dim.clone(),
                        name: name.clone(),
                        full: full.clone(),
                        file_count: count,
                    })
                } else {
                    None
                }
            })
            .collect();

        for aid in [ASPECT_ID_LANDSCAPE, ASPECT_ID_PORTRAIT, ASPECT_ID_SQUARE] {
            if let Some(name) = aspect_info_by_id(aid) {
                let count = *facet_counts.get(&aid).unwrap_or(&0);
                let full = format_tag_full(AUTO_ASPECT_DIM, name);
                if count > 0 || active_filter_tags.contains(full.as_str()) {
                    facets.push(TagSummary {
                        id: aid,
                        dimension: AUTO_ASPECT_DIM.to_string(),
                        name: name.to_string(),
                        full,
                        file_count: count,
                    });
                }
            }
        }

        facets.sort_by(|a, b| {
            ctx.dim_rank(filter.root_id, &a.dimension)
                .cmp(&ctx.dim_rank(filter.root_id, &b.dimension))
                .then_with(|| a.dimension.cmp(&b.dimension))
                .then_with(|| b.file_count.cmp(&a.file_count))
                .then_with(|| a.name.cmp(&b.name))
        });

        Ok(BrowseResult {
            current_folder,
            breadcrumbs,
            subfolders,
            series_cards,
            files,
            total_files,
            facets,
            duration_min_sec,
            duration_max_sec,
        })
    }

    pub fn get_file_by_id(&self, file_id: i64, thumbs_dir: &Path) -> Result<Option<FileEntry>> {
        let raw = self
            .conn
            .query_row(
                "SELECT id, root_id, folder_id, rel_path, filename, ext, media_type,
                        size, mtime, md5, width, height, duration_sec,
                        video_codec, audio_codec, episode_num
                 FROM files WHERE id = ?1",
                params![file_id],
                map_file_raw,
            )
            .optional()?;
        let Some(f) = raw else {
            return Ok(None);
        };
        let ctx = self.load_context(Some(f.root_id))?;
        let root_path = ctx
            .root_paths
            .get(&f.root_id)
            .map(|s| s.as_str())
            .unwrap_or("");
        let abs_path = join_root_rel(root_path, &f.rel_path)
            .to_string_lossy()
            .to_string();
        let has_thumb = thumbs_dir.join(format!("{}.jpg", f.id)).exists();
        let tags = ctx.build_file_badges(f.id, f.folder_id);
        let folder_name = ctx
            .folders_map
            .get(&f.folder_id)
            .map(|d| d.name.clone())
            .unwrap_or_default();
        let series_folder_id = ctx.nearest_series.get(&f.folder_id).copied().flatten();
        let series_name = series_folder_id
            .and_then(|sfid| ctx.folders_map.get(&sfid))
            .map(|d| d.name.clone());
        Ok(Some(FileEntry {
            id: f.id,
            root_id: f.root_id,
            folder_id: f.folder_id,
            folder_name,
            series_folder_id,
            series_name,
            rel_path: f.rel_path,
            abs_path,
            filename: f.filename,
            ext: f.ext,
            media_type: f.media_type,
            size: f.size,
            mtime: f.mtime,
            md5: f.md5,
            width: f.width,
            height: f.height,
            duration_sec: f.duration_sec,
            video_codec: f.video_codec,
            audio_codec: f.audio_codec,
            episode_num: f.episode_num,
            has_thumb,
            tags,
        }))
    }

    pub fn stats(&self, root_id: Option<i64>) -> Result<StatsSummary> {
        let (root_count, folder_count, file_count): (i64, i64, i64) = match root_id {
            Some(rid) => {
                let rc: i64 = self.conn.query_row(
                    "SELECT COUNT(*) FROM roots WHERE id = ?1",
                    params![rid],
                    |r| r.get(0),
                )?;
                let fc: i64 = self.conn.query_row(
                    "SELECT COUNT(*) FROM folders WHERE root_id = ?1",
                    params![rid],
                    |r| r.get(0),
                )?;
                let flc: i64 = self.conn.query_row(
                    "SELECT COUNT(*) FROM files WHERE missing = 0 AND root_id = ?1",
                    params![rid],
                    |r| r.get(0),
                )?;
                (rc, fc, flc)
            }
            None => {
                let rc: i64 =
                    self.conn
                        .query_row("SELECT COUNT(*) FROM roots", [], |r| r.get(0))?;
                let fc: i64 =
                    self.conn
                        .query_row("SELECT COUNT(*) FROM folders", [], |r| r.get(0))?;
                let flc: i64 = self.conn.query_row(
                    "SELECT COUNT(*) FROM files WHERE missing = 0",
                    [],
                    |r| r.get(0),
                )?;
                (rc, fc, flc)
            }
        };

        let ctx = self.load_context(root_id)?;
        let mut untagged_count = 0usize;
        if let Some(rid) = root_id {
            let mut stmt = self
                .conn
                .prepare("SELECT id, folder_id FROM files WHERE missing = 0 AND root_id = ?1")?;
            let rows = stmt.query_map(params![rid], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
            })?;
            for row in rows {
                let (fid, did) = row?;
                if !ctx.has_any_tag(fid, did) {
                    untagged_count += 1;
                }
            }
        } else {
            let mut stmt = self
                .conn
                .prepare("SELECT id, folder_id FROM files WHERE missing = 0")?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?;
            for row in rows {
                let (fid, did) = row?;
                if !ctx.has_any_tag(fid, did) {
                    untagged_count += 1;
                }
            }
        }

        Ok(StatsSummary {
            root_count,
            folder_count,
            file_count,
            untagged_count,
        })
    }
}
