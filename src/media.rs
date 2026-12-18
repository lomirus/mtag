use anyhow::{Context, Result};
use md5::{Digest, Md5};
use regex::Regex;
use serde::Deserialize;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Default)]
pub struct MediaMeta {
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub duration_sec: Option<f64>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
}

pub fn classify_media_type(ext: &str) -> Option<&'static str> {
    match ext.to_ascii_lowercase().as_str() {
        "mp4" | "mkv" | "mov" | "webm" | "avi" | "m4v" | "flv" | "wmv" | "ts" | "m2ts" | "mpg"
        | "mpeg" | "rmvb" | "3gp" | "ogv" => Some("video"),
        "mp3" | "flac" | "wav" | "m4a" | "aac" | "ogg" | "opus" | "wma" | "alac" => Some("audio"),
        "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "avif" | "heic" => Some("image"),
        _ => None,
    }
}

/// Compute file MD5 with cancellation check on every 1 MiB chunk
pub fn compute_md5_cancellable(path: &Path, cancel: &AtomicBool) -> Result<Option<String>> {
    let mut file =
        File::open(path).with_context(|| format!("Failed to read file for MD5: {}", path.display()))?;
    let mut hasher = Md5::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(Some(hex::encode(hasher.finalize())))
}

/// Compute a fast partial content fingerprint (size + head/middle/tail 64 KiB samples).
/// Enables instant move/rename detection on large video libraries without hashing gigabytes.
pub fn compute_quick_hash(path: &Path, size: i64) -> Result<String> {
    const SAMPLE_LEN: u64 = 64 * 1024;
    let mut file = File::open(path)
        .with_context(|| format!("Failed to read file for quick hash: {}", path.display()))?;
    let u_size = size.max(0) as u64;
    let mut hasher = Md5::new();
    hasher.update(u_size.to_le_bytes());

    if u_size <= SAMPLE_LEN * 3 {
        let mut buf = vec![0u8; (u_size as usize).max(1)];
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
    } else {
        let mut buf = vec![0u8; SAMPLE_LEN as usize];
        let offsets = [0u64, (u_size - SAMPLE_LEN) / 2, u_size - SAMPLE_LEN];
        for off in offsets {
            file.seek(SeekFrom::Start(off))?;
            let mut remaining = SAMPLE_LEN as usize;
            let mut filled = 0usize;
            while remaining > 0 {
                let n = file.read(&mut buf[filled..filled + remaining])?;
                if n == 0 {
                    break;
                }
                filled += n;
                remaining -= n;
            }
            hasher.update(&buf[..filled]);
        }
    }

    Ok(hex::encode(hasher.finalize()))
}

#[derive(Debug, Deserialize)]
struct FfprobeOutput {
    #[serde(default)]
    streams: Vec<FfprobeStream>,
    format: Option<FfprobeFormat>,
}

#[derive(Debug, Deserialize)]
struct FfprobeStream {
    codec_type: Option<String>,
    codec_name: Option<String>,
    width: Option<i64>,
    height: Option<i64>,
    duration: Option<String>,
    tags: Option<FfprobeStreamTags>,
    #[serde(default)]
    side_data_list: Vec<FfprobeSideData>,
}

#[derive(Debug, Deserialize)]
struct FfprobeStreamTags {
    rotate: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FfprobeSideData {
    rotation: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct FfprobeFormat {
    duration: Option<String>,
}

/// 调用 ffprobe 提取视频/音频/图片基础技术元数据（自动处理旋转角）
pub fn probe_media(path: &Path) -> MediaMeta {
    let mut meta = MediaMeta::default();

    let output = Command::new("ffprobe")
        .args([
            "-v",
            "quiet",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
        ])
        .arg(path)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output();

    let Ok(out) = output else {
        return meta;
    };
    if !out.status.success() {
        return meta;
    }

    let Ok(parsed) = serde_json::from_slice::<FfprobeOutput>(&out.stdout) else {
        return meta;
    };

    if let Some(fmt) = parsed.format {
        if let Some(d) = fmt.duration.and_then(|s| s.parse::<f64>().ok()) {
            meta.duration_sec = Some(d);
        }
    }

    for stream in parsed.streams {
        match stream.codec_type.as_deref() {
            Some("video") => {
                if meta.video_codec.is_none() {
                    meta.video_codec = stream.codec_name;
                }
                if meta.width.is_none() {
                    if let (Some(mut w), Some(mut h)) = (stream.width, stream.height) {
                        // 检测旋转元数据（90 / -90 / 270 度交换宽高，避免把竖屏手机视频误判为横屏）
                        let mut rotation = stream
                            .tags
                            .and_then(|t| t.rotate)
                            .and_then(|r| r.parse::<i64>().ok())
                            .unwrap_or(0);
                        if rotation == 0 {
                            for sd in stream.side_data_list {
                                if let Some(rot) = sd.rotation {
                                    rotation = rot;
                                    break;
                                }
                            }
                        }
                        if rotation.abs() % 180 == 90 {
                            std::mem::swap(&mut w, &mut h);
                        }
                        meta.width = Some(w);
                        meta.height = Some(h);
                    }
                }
                if meta.duration_sec.is_none() {
                    if let Some(d) = stream.duration.and_then(|s| s.parse::<f64>().ok()) {
                        meta.duration_sec = Some(d);
                    }
                }
            }
            Some("audio") => {
                if meta.audio_codec.is_none() {
                    meta.audio_codec = stream.codec_name;
                }
                if meta.duration_sec.is_none() {
                    if let Some(d) = stream.duration.and_then(|s| s.parse::<f64>().ok()) {
                        meta.duration_sec = Some(d);
                    }
                }
            }
            _ => {}
        }
    }

    meta
}

/// 生成独立存放在软件数据目录的轻量缩略图（绝不修改原目录）
pub fn generate_video_thumbnail(video_path: &Path, thumb_path: &Path, duration_sec: Option<f64>) -> bool {
    if thumb_path.exists() {
        return true;
    }
    let seek_sec = match duration_sec {
        Some(d) if d > 10.0 => (d * 0.15).min(30.0),
        Some(d) if d > 2.0 => d * 0.25,
        _ => 0.0,
    };
    let seek_str = format!("{:.2}", seek_sec);

    let status = Command::new("ffmpeg")
        .args(["-y", "-v", "quiet", "-ss", &seek_str, "-i"])
        .arg(video_path)
        .args([
            "-frames:v",
            "1",
            "-vf",
            "scale='min(480,iw)':-2",
            "-q:v",
            "5",
        ])
        .arg(thumb_path)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    matches!(status, Ok(s) if s.success()) && thumb_path.exists()
}

/// Natural sort comparison (zero heap allocations): compares embedded numbers numerically so "1-3.mp4" < "1-11.mp4"
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let mut sa = a;
    let mut sb = b;

    loop {
        if sa.is_empty() && sb.is_empty() {
            return Ordering::Equal;
        }
        if sa.is_empty() {
            return Ordering::Less;
        }
        if sb.is_empty() {
            return Ordering::Greater;
        }

        let ba = sa.as_bytes()[0];
        let bb = sb.as_bytes()[0];
        if ba.is_ascii_digit() && bb.is_ascii_digit() {
            let da = sa
                .as_bytes()
                .iter()
                .position(|c| !c.is_ascii_digit())
                .unwrap_or(sa.len());
            let db = sb
                .as_bytes()
                .iter()
                .position(|c| !c.is_ascii_digit())
                .unwrap_or(sb.len());
            let na = &sa[..da];
            let nb = &sb[..db];
            sa = &sa[da..];
            sb = &sb[db..];

            let ta = na.trim_start_matches('0');
            let tb = nb.trim_start_matches('0');
            let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
            if ord != Ordering::Equal {
                return ord;
            }
            let len_ord = na.len().cmp(&nb.len());
            if len_ord != Ordering::Equal {
                return len_ord;
            }
        } else if ba < 128 && bb < 128 {
            let la = ba.to_ascii_lowercase();
            let lb = bb.to_ascii_lowercase();
            sa = &sa[1..];
            sb = &sb[1..];
            if la != lb {
                return la.cmp(&lb);
            }
        } else {
            let ca = sa.chars().next().unwrap();
            let cb = sb.chars().next().unwrap();
            sa = &sa[ca.len_utf8()..];
            sb = &sb[cb.len_utf8()..];
            let la = ca.to_lowercase().next().unwrap_or(ca);
            let lb = cb.to_lowercase().next().unwrap_or(cb);
            if la != lb {
                return la.cmp(&lb);
            }
        }
    }
}

/// Extract episode number from common naming patterns
/// (S01E05, 1-11, 1~10, EP05, 第1集, 01.mp4, "Title 1.mp4", etc.)
pub fn extract_episode_num(filename: &str) -> Option<f64> {
    extract_episode_num_in_folder(filename, None)
}

/// Extract episode number with optional parent folder name context (helps "FolderName1.0-sub.mp4")
pub fn extract_episode_num_in_folder(filename: &str, folder_name: Option<&str>) -> Option<f64> {
    static RE_SEASON_EP: OnceLock<Regex> = OnceLock::new();
    static RE_RANGE_ONLY: OnceLock<Regex> = OnceLock::new();
    static RE_RANGE_ZH: OnceLock<Regex> = OnceLock::new();
    static RE_PAIR: OnceLock<Regex> = OnceLock::new();
    static RE_EP: OnceLock<Regex> = OnceLock::new();
    static RE_ZH: OnceLock<Regex> = OnceLock::new();
    static RE_LEADING_NUM: OnceLock<Regex> = OnceLock::new();
    static RE_TRAILING_NUM: OnceLock<Regex> = OnceLock::new();

    let stem = Path::new(filename)
        .file_stem()
        .map(|s| s.to_string_lossy())
        .unwrap_or_default();
    let stem_trimmed = stem.trim();

    // 1. S01E05
    let re_se =
        RE_SEASON_EP.get_or_init(|| Regex::new(r"(?i)S(\d{1,2})\s*E(\d{1,4}(?:\.\d+)?)").unwrap());
    if let Some(cap) = re_se.captures(stem_trimmed) {
        let s: f64 = cap.get(1)?.as_str().parse().ok()?;
        let e: f64 = cap.get(2)?.as_str().parse().ok()?;
        return Some(s * 10000.0 + e);
    }

    // 2. Pure range like "1~5", "1~10", "6~10", "4~5"
    let re_range =
        RE_RANGE_ONLY.get_or_init(|| Regex::new(r"^(\d{1,4})\s*[~～]\s*(\d{1,4})$").unwrap());
    if let Some(cap) = re_range.captures(stem_trimmed) {
        return cap.get(1)?.as_str().parse().ok();
    }

    // 3. Chinese episode range like "《标题》1-10集" or "1~10集"
    let re_range_zh = RE_RANGE_ZH
        .get_or_init(|| Regex::new(r"(\d{1,4})\s*[-~～]\s*(\d{1,4})\s*[集话期話]").unwrap());
    if let Some(cap) = re_range_zh.captures(stem_trimmed) {
        return cap.get(1)?.as_str().parse().ok();
    }

    // 4. Season-episode pair like "1-1", "1-11", "2_05"
    let re_pair = RE_PAIR
        .get_or_init(|| Regex::new(r"^(\d{1,3})\s*[-_]\s*(\d{1,4})(?:$|[\s._\-])").unwrap());
    if let Some(cap) = re_pair.captures(stem_trimmed) {
        let s: f64 = cap.get(1)?.as_str().parse().ok()?;
        let e: f64 = cap.get(2)?.as_str().parse().ok()?;
        return Some(s * 10000.0 + e);
    }

    // 5. EP05 / E05
    let re_ep = RE_EP.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[\s._\-\[\(])(?:EP|E)(\d{1,4}(?:\.\d+)?)(?:$|[\s._\-\]\)])").unwrap()
    });
    if let Some(cap) = re_ep.captures(stem_trimmed) {
        return cap.get(1)?.as_str().parse().ok();
    }

    // 6. Chinese "第1集" / "第05话"
    let re_zh =
        RE_ZH.get_or_init(|| Regex::new(r"第\s*(\d{1,4}(?:\.\d+)?)\s*[集话期話]").unwrap());
    if let Some(cap) = re_zh.captures(stem_trimmed) {
        return cap.get(1)?.as_str().parse().ok();
    }

    // 7. Leading episode number like "0.mov", "1.mp4", "01_title.mp4" (excludes long IDs >4 digits)
    let re_lead =
        RE_LEADING_NUM.get_or_init(|| Regex::new(r"^(\d{1,4})(?:$|[\s._\-])").unwrap());
    if let Some(cap) = re_lead.captures(stem_trimmed) {
        return cap.get(1)?.as_str().parse().ok();
    }

    // 8. Folder name prefix immediately followed by episode number, e.g. "ShowTitle1.5-extra"
    if let Some(fname) = folder_name.map(str::trim).filter(|s| s.chars().count() >= 2) {
        if let Some(rest) = stem_trimmed.strip_prefix(fname) {
            let rest = rest.trim_start_matches([' ', '_', '-', '.']);
            let mut num_str = String::new();
            let mut seen_dot = false;
            for ch in rest.chars() {
                if ch.is_ascii_digit() {
                    num_str.push(ch);
                } else if ch == '.' && !seen_dot && !num_str.is_empty() {
                    seen_dot = true;
                    num_str.push(ch);
                } else {
                    break;
                }
            }
            let num_str = num_str.trim_end_matches('.');
            if !num_str.is_empty() && num_str.len() <= 6 {
                if let Ok(val) = num_str.parse::<f64>() {
                    return Some(val);
                }
            }
        }
    }

    // 9. Trailing episode number like "剧名1.mp4", "剧名 2.mp4" (must have non-digit prefix, 1-3 digits, not a year)
    let re_trail =
        RE_TRAILING_NUM.get_or_init(|| Regex::new(r"[^\d](\d{1,3}(?:\.\d)?)$").unwrap());
    if let Some(cap) = re_trail.captures(stem_trimmed) {
        if let Ok(val) = cap.get(1)?.as_str().parse::<f64>() {
            return Some(val);
        }
    }

    None
}

/// True when a filename is purely an episode/range token (e.g. "1.mp4", "10.mp4", "1-4.mp4", "1~10.mp4", "《剧名》1-10集.mp4"),
/// meaning the parent folder carries the title even if only 1 file exists inside.
pub fn is_pure_episode_or_range_filename(filename: &str) -> bool {
    static RE_PURE: OnceLock<Regex> = OnceLock::new();
    static RE_RANGE_ZH: OnceLock<Regex> = OnceLock::new();

    let stem = Path::new(filename)
        .file_stem()
        .map(|s| s.to_string_lossy())
        .unwrap_or_default();
    let s = stem.trim();

    let re_pure = RE_PURE.get_or_init(|| {
        Regex::new(r"(?i)^(?:S\d{1,2}\s*E\d{1,4}|(?:EP|E)?\d{1,4}(?:\s*[-~～_]\s*\d{1,4})?|第\s*\d{1,4}(?:\s*[-~～]\s*\d{1,4})?\s*[集话期話])$").unwrap()
    });
    if re_pure.is_match(s) {
        return true;
    }

    let re_range_zh = RE_RANGE_ZH
        .get_or_init(|| Regex::new(r"\d{1,4}\s*[-~～]\s*\d{1,4}\s*[集话期話]").unwrap());
    re_range_zh.is_match(s)
}
