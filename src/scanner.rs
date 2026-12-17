use crate::config::{normalize_abs_path, normalize_rel_path};
use crate::db::{Database, UpsertFileInput};
use crate::media::{
    classify_media_type, compute_md5, extract_episode_num, generate_video_thumbnail, probe_media,
};
use anyhow::Result;
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;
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
            compute_md5: true,
            generate_thumbs: true,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ScanReport {
    pub root_id: i64,
    pub root_path: String,
    pub added: usize,
    pub updated: usize,
    pub relocated: usize,
    pub unchanged: usize,
    pub pruned_folders: usize,
}

/// 对指定目录执行增量、只读扫描，绝不修改原文件或在原目录写入任何文件
pub fn scan_directory(
    db: &Database,
    root_dir: &Path,
    thumbs_dir: &Path,
    opts: ScanOptions,
) -> Result<ScanReport> {
    let abs_root = normalize_abs_path(root_dir)?;
    let root = db.add_or_get_root(&abs_root, None)?;
    let root_path = Path::new(&abs_root);

    db.mark_root_files_missing(root.id)?;

    let mut folder_cache: HashMap<String, i64> = HashMap::new();
    let root_folder_id = db.ensure_folder(root.id, None, "", &root.name)?;
    folder_cache.insert(String::new(), root_folder_id);

    let mut report = ScanReport {
        root_id: root.id,
        root_path: abs_root.clone(),
        ..Default::default()
    };

    for entry in WalkDir::new(root_path).follow_links(false).into_iter() {
        let Ok(entry) = entry else {
            continue;
        };
        let path = entry.path();
        if path == root_path {
            continue;
        }
        // 跳过常见的隐藏系统目录（如 .git / .TagStudio / .ts / $RECYCLE.BIN）
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            if name.starts_with('.') || name.eq_ignore_ascii_case("$RECYCLE.BIN") || name.eq_ignore_ascii_case("System Volume Information") {
                continue;
            }
        }

        if entry.file_type().is_dir() {
            if let Ok(rel) = path.strip_prefix(root_path) {
                let _ = ensure_folder_chain(db, root.id, rel, &mut folder_cache);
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
        let rel_path = normalize_rel_path(rel_path_buf);
        let parent_rel = rel_path_buf.parent().unwrap_or_else(|| Path::new(""));
        let folder_id = ensure_folder_chain(db, root.id, parent_rel, &mut folder_cache)?;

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

        // 增量检查：大小与修改时间未变则跳过 ffprobe 与重复哈希
        if let Some((existing_id, existing_md5)) =
            db.touch_unchanged_file(root.id, folder_id, &rel_path, size, mtime)?
        {
            if opts.compute_md5 && existing_md5.is_none() {
                if let Ok(hash) = compute_md5(path) {
                    let _ = db.update_file_md5(existing_id, &hash);
                }
            }
            if opts.generate_thumbs && media_type == "video" {
                let thumb_path = thumbs_dir.join(format!("{}.jpg", existing_id));
                if !thumb_path.exists() {
                    let _ = generate_video_thumbnail(path, &thumb_path, None);
                }
            }
            report.unchanged += 1;
            continue;
        }

        let filename = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| rel_path.clone());
        let episode_num = extract_episode_num(&filename);

        let md5 = if opts.compute_md5 {
            compute_md5(path).ok()
        } else {
            None
        };

        // 如果文件是从别处移动/重命名过来的，靠 MD5 + size 自动认回原记录并保留所有标签！
        if let Some(ref hash) = md5 {
            if let Some(relocated_id) = db.try_relocate_by_md5(
                hash,
                size,
                root.id,
                folder_id,
                &rel_path,
                &filename,
                mtime,
                episode_num,
            )? {
                if opts.generate_thumbs && media_type == "video" {
                    let thumb_path = thumbs_dir.join(format!("{}.jpg", relocated_id));
                    if !thumb_path.exists() {
                        let _ = generate_video_thumbnail(path, &thumb_path, None);
                    }
                }
                report.relocated += 1;
                continue;
            }
        }

        let media_meta = probe_media(path);
        let input = UpsertFileInput {
            root_id: root.id,
            folder_id,
            rel_path,
            filename,
            ext,
            media_type: media_type.to_string(),
            size,
            mtime,
            md5,
            width: media_meta.width,
            height: media_meta.height,
            duration_sec: media_meta.duration_sec,
            video_codec: media_meta.video_codec,
            audio_codec: media_meta.audio_codec,
            episode_num,
        };

        let file_id = db.upsert_file(&input)?;
        if opts.generate_thumbs && media_type == "video" {
            let thumb_path = thumbs_dir.join(format!("{}.jpg", file_id));
            let _ = generate_video_thumbnail(path, &thumb_path, media_meta.duration_sec);
        }
        report.added += 1;
    }

    report.pruned_folders = db.prune_empty_folders(root.id)?;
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
