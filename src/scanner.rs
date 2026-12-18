use crate::config::{normalize_abs_path, normalize_rel_path};
use crate::db::{Database, UpsertFileInput};
use crate::media::{
    classify_media_type, compute_md5_cancellable, compute_quick_hash, extract_episode_num,
    generate_video_thumbnail, probe_media,
};
use anyhow::Result;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;

#[derive(Debug, Clone, Copy)]
pub struct ScanOptions {
    pub compute_md5: bool,
    pub generate_thumbs: bool,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            compute_md5: false,
            generate_thumbs: false,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ScanReport {
    pub root_id: i64,
    pub root_path: String,
    pub added: usize,
    pub relocated: usize,
    pub unchanged: usize,
    pub pruned_folders: usize,
    pub cancelled: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ScanStatus {
    pub running: bool,
    pub cancelling: bool,
    pub cancelled: bool,
    pub root_id: Option<i64>,
    pub total: usize,
    pub processed: usize,
    pub current_file: String,
    pub added: usize,
    pub relocated: usize,
    pub unchanged: usize,
    pub error: Option<String>,
}

struct DiscoveredFile {
    abs_path: PathBuf,
    rel_path_buf: PathBuf,
    ext: String,
    media_type: &'static str,
    size: i64,
    mtime: i64,
}

/// Read-only, incremental, cancellable directory scanner.
/// Releases the database mutex during disk I/O (ffprobe/MD5/thumbnails) so the UI stays responsive.
pub fn scan_directory(
    db_mutex: &Mutex<Database>,
    root_dir: &Path,
    thumbs_dir: &Path,
    opts: ScanOptions,
    cancel: &AtomicBool,
    progress: Option<&Mutex<ScanStatus>>,
) -> Result<ScanReport> {
    let abs_root = normalize_abs_path(root_dir)?;
    let root_path = Path::new(&abs_root);

    let (root_id, root_folder_id) = {
        let db = db_mutex.lock().unwrap();
        let root = db.add_or_get_root(&abs_root, None)?;
        let rfid = db.ensure_folder(root.id, None, "", &root.name)?;
        (root.id, rfid)
    };

    if let Some(st_lock) = progress {
        let mut st = st_lock.lock().unwrap();
        st.root_id = Some(root_id);
    }

    let mut folder_cache: HashMap<String, i64> = HashMap::new();
    folder_cache.insert(String::new(), root_folder_id);

    let mut report = ScanReport {
        root_id,
        root_path: abs_root.clone(),
        ..Default::default()
    };

    // Phase 1: fast directory walk to register folder structure & count total media files
    let mut discovered_dirs: Vec<PathBuf> = Vec::new();
    let mut discovered_files: Vec<DiscoveredFile> = Vec::new();

    for entry in WalkDir::new(root_path).follow_links(false).into_iter() {
        if cancel.load(Ordering::Relaxed) {
            report.cancelled = true;
            return Ok(report);
        }
        let Ok(entry) = entry else {
            continue;
        };
        let path = entry.path();
        if path == root_path {
            continue;
        }
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            if name.starts_with('.')
                || name.eq_ignore_ascii_case("$RECYCLE.BIN")
                || name.eq_ignore_ascii_case("System Volume Information")
            {
                continue;
            }
        }

        if entry.file_type().is_dir() {
            if let Ok(rel) = path.strip_prefix(root_path) {
                discovered_dirs.push(rel.to_path_buf());
            }
            continue;
        }

        if !entry.file_type().is_file() {
            continue;
        }

        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let Some(media_type) = classify_media_type(&ext) else {
            continue;
        };

        let Ok(rel_path_buf) = path.strip_prefix(root_path) else {
            continue;
        };
        let Ok(fs_meta) = entry.metadata() else {
            continue;
        };
        let size = fs_meta.len() as i64;
        let mtime = fs_meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        discovered_files.push(DiscoveredFile {
            abs_path: path.to_path_buf(),
            rel_path_buf: rel_path_buf.to_path_buf(),
            ext,
            media_type,
            size,
            mtime,
        });
    }

    // Batch-register discovered directories in a short lock
    {
        let db = db_mutex.lock().unwrap();
        for rel_dir in &discovered_dirs {
            let _ = ensure_folder_chain(&db, root_id, rel_dir, &mut folder_cache);
        }
    }

    if let Some(p) = progress {
        let mut st = p.lock().unwrap();
        st.total += discovered_files.len();
    }

    let seen_ids: Mutex<HashSet<i64>> = Mutex::new(HashSet::with_capacity(discovered_files.len()));
    let moved_folders: Mutex<HashMap<i64, HashSet<i64>>> = Mutex::new(HashMap::new());
    let folder_cache = Mutex::new(folder_cache);
    let next_idx = AtomicUsize::new(0);
    let report_mutex = Mutex::new(report);
    let worker_count = std::thread::available_parallelism()
        .map(|n| n.get().clamp(2, 6))
        .unwrap_or(4);

    // Phase 2: process files in parallel worker threads (greatly speeds up ffprobe on large libraries)
    std::thread::scope(|s| {
        for _ in 0..worker_count {
            s.spawn(|| {
                loop {
                    if cancel.load(Ordering::Relaxed) {
                        report_mutex.lock().unwrap().cancelled = true;
                        break;
                    }
                    let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                    if idx >= discovered_files.len() {
                        break;
                    }
                    let item = &discovered_files[idx];

                    let rel_path = normalize_rel_path(&item.rel_path_buf);
                    let parent_rel = item
                        .rel_path_buf
                        .parent()
                        .unwrap_or_else(|| Path::new(""));
                    let filename = item
                        .abs_path
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| rel_path.clone());

                    if let Some(p) = progress {
                        let mut st = p.lock().unwrap();
                        st.current_file = filename.clone();
                    }

                    // Fast check under short DB lock
                    let folder_and_hit = {
                        let db = db_mutex.lock().unwrap();
                        let mut fc = folder_cache.lock().unwrap();
                        match ensure_folder_chain(&db, root_id, parent_rel, &mut fc) {
                            Ok(fid) => db
                                .touch_unchanged_file(root_id, fid, &rel_path, item.size, item.mtime)
                                .ok()
                                .map(|hit| (fid, hit)),
                            Err(_) => None,
                        }
                    };
                    let Some((folder_id, unchanged_hit)) = folder_and_hit else {
                        continue;
                    };

                    if let Some((existing_id, existing_md5, existing_qhash)) = unchanged_hit {
                        seen_ids.lock().unwrap().insert(existing_id);

                        if existing_qhash.is_none() {
                            if let Ok(qhash) = compute_quick_hash(&item.abs_path, item.size) {
                                let db = db_mutex.lock().unwrap();
                                let _ = db.update_file_quick_hash(existing_id, &qhash);
                            }
                        }

                        if opts.compute_md5 && existing_md5.is_none() {
                            match compute_md5_cancellable(&item.abs_path, cancel) {
                                Ok(Some(hash)) => {
                                    let db = db_mutex.lock().unwrap();
                                    let _ = db.update_file_md5(existing_id, &hash);
                                }
                                Ok(None) => {
                                    report_mutex.lock().unwrap().cancelled = true;
                                    break;
                                }
                                Err(_) => {}
                            }
                        }
                        if opts.generate_thumbs && item.media_type == "video" {
                            let thumb_path = thumbs_dir.join(format!("{}.jpg", existing_id));
                            if !thumb_path.exists() {
                                let _ = generate_video_thumbnail(&item.abs_path, &thumb_path, None);
                            }
                        }

                        report_mutex.lock().unwrap().unchanged += 1;
                        if let Some(p) = progress {
                            let mut st = p.lock().unwrap();
                            st.processed += 1;
                            st.unchanged += 1;
                        }
                        continue;
                    }

                    let episode_num = extract_episode_num(&filename);
                    let quick_hash = compute_quick_hash(&item.abs_path, item.size).ok();

                    // Fast automatic move/rename relocation via partial content fingerprint (no full MD5 required)
                    if let Some(ref qh) = quick_hash {
                        let relocated = {
                            let db = db_mutex.lock().unwrap();
                            db.try_relocate_by_quick_hash(
                                qh,
                                item.size,
                                root_id,
                                folder_id,
                                &rel_path,
                                &filename,
                                &item.ext,
                                item.mtime,
                                episode_num,
                            )
                            .ok()
                            .flatten()
                        };
                        if let Some((rid, old_fid)) = relocated {
                            seen_ids.lock().unwrap().insert(rid);
                            if old_fid != folder_id {
                                moved_folders
                                    .lock()
                                    .unwrap()
                                    .entry(old_fid)
                                    .or_default()
                                    .insert(folder_id);
                            }
                            if opts.generate_thumbs && item.media_type == "video" {
                                let thumb_path = thumbs_dir.join(format!("{}.jpg", rid));
                                if !thumb_path.exists() {
                                    let _ = generate_video_thumbnail(&item.abs_path, &thumb_path, None);
                                }
                            }
                            report_mutex.lock().unwrap().relocated += 1;
                            if let Some(p) = progress {
                                let mut st = p.lock().unwrap();
                                st.processed += 1;
                                st.relocated += 1;
                            }
                            continue;
                        }
                    }

                    let md5 = if opts.compute_md5 {
                        match compute_md5_cancellable(&item.abs_path, cancel) {
                            Ok(Some(h)) => Some(h),
                            Ok(None) => {
                                report_mutex.lock().unwrap().cancelled = true;
                                break;
                            }
                            Err(_) => None,
                        }
                    } else {
                        None
                    };

                    if let Some(ref hash) = md5 {
                        let relocated = {
                            let db = db_mutex.lock().unwrap();
                            db.try_relocate_by_md5(
                                hash,
                                quick_hash.as_deref(),
                                item.size,
                                root_id,
                                folder_id,
                                &rel_path,
                                &filename,
                                &item.ext,
                                item.mtime,
                                episode_num,
                            )
                            .ok()
                            .flatten()
                        };
                        if let Some((rid, old_fid)) = relocated {
                            seen_ids.lock().unwrap().insert(rid);
                            if old_fid != folder_id {
                                moved_folders
                                    .lock()
                                    .unwrap()
                                    .entry(old_fid)
                                    .or_default()
                                    .insert(folder_id);
                            }
                            if opts.generate_thumbs && item.media_type == "video" {
                                let thumb_path = thumbs_dir.join(format!("{}.jpg", rid));
                                if !thumb_path.exists() {
                                    let _ = generate_video_thumbnail(&item.abs_path, &thumb_path, None);
                                }
                            }
                            report_mutex.lock().unwrap().relocated += 1;
                            if let Some(p) = progress {
                                let mut st = p.lock().unwrap();
                                st.processed += 1;
                                st.relocated += 1;
                            }
                            continue;
                        }
                    }

                    if cancel.load(Ordering::Relaxed) {
                        report_mutex.lock().unwrap().cancelled = true;
                        break;
                    }

                    // Run ffprobe concurrently outside DB lock
                    let media_meta = probe_media(&item.abs_path);
                    let input = UpsertFileInput {
                        root_id,
                        folder_id,
                        rel_path,
                        filename,
                        ext: item.ext.clone(),
                        media_type: item.media_type.to_string(),
                        size: item.size,
                        mtime: item.mtime,
                        md5,
                        quick_hash,
                        width: media_meta.width,
                        height: media_meta.height,
                        duration_sec: media_meta.duration_sec,
                        video_codec: media_meta.video_codec,
                        audio_codec: media_meta.audio_codec,
                        episode_num,
                    };

                    let file_id = {
                        let db = db_mutex.lock().unwrap();
                        db.upsert_file(&input).ok()
                    };
                    let Some(file_id) = file_id else {
                        continue;
                    };
                    seen_ids.lock().unwrap().insert(file_id);

                    if opts.generate_thumbs && item.media_type == "video" {
                        let thumb_path = thumbs_dir.join(format!("{}.jpg", file_id));
                        let _ = generate_video_thumbnail(&item.abs_path, &thumb_path, media_meta.duration_sec);
                    }

                    report_mutex.lock().unwrap().added += 1;
                    if let Some(p) = progress {
                        let mut st = p.lock().unwrap();
                        st.processed += 1;
                        st.added += 1;
                    }
                }
            });
        }
    });

    let mut report = report_mutex.into_inner().unwrap();
    let seen_ids = seen_ids.into_inner().unwrap();
    let moved_folders = moved_folders.into_inner().unwrap();

    // Only prune missing files & empty folders if scan completed without cancellation
    if !report.cancelled {
        let db = db_mutex.lock().unwrap();
        let _ = db.mark_unseen_files_missing(root_id, &seen_ids);
        let _ = db.migrate_relocated_folder_metadata(root_id, &moved_folders);
        report.pruned_folders = db.prune_empty_folders(root_id)?;
        let _ = db.auto_detect_series_folders(Some(root_id));
    }

    Ok(report)
}

fn ensure_folder_chain(
    db: &Database,
    root_id: i64,
    rel_dir: &Path,
    cache: &mut HashMap<String, i64>,
) -> Result<i64> {
    let rel_str = normalize_rel_path(rel_dir);
    if let Some(&id) = cache.get(&rel_str) {
        return Ok(id);
    }

    let mut parent_id = *cache.get("").expect("root folder must be in cache");
    let mut acc = String::new();
    for seg in rel_str.split('/') {
        if seg.is_empty() {
            continue;
        }
        if !acc.is_empty() {
            acc.push('/');
        }
        acc.push_str(seg);
        if let Some(&id) = cache.get(&acc) {
            parent_id = id;
        } else {
            let id = db.ensure_folder(root_id, Some(parent_id), &acc, seg)?;
            cache.insert(acc.clone(), id);
            parent_id = id;
        }
    }
    Ok(parent_id)
}
