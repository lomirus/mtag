use super::{AppState, err_response};
use crate::media::generate_video_thumbnail;
use axum::body::Body;
use axum::extract::{Path as AxumPath, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;

pub(super) async fn api_thumb(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
) -> Response {
    let thumb = state.paths.thumbs_dir.join(format!("{}.jpg", id));
    if let Ok(bytes) = tokio::fs::read(&thumb).await {
        return (
            [
                (header::CONTENT_TYPE, "image/jpeg"),
                (header::CACHE_CONTROL, "public, max-age=86400"),
            ],
            bytes,
        )
            .into_response();
    }

    // Lazy on-demand thumbnail generation (rate-limited by semaphore)
    let info = {
        let db = state.db.lock().unwrap();
        db.get_file_thumb_info(id).ok().flatten()
    };
    let Some((abs_path, media_type, duration_sec)) = info else {
        return StatusCode::NOT_FOUND.into_response();
    };

    if media_type == "image" {
        if let Ok(bytes) = tokio::fs::read(&abs_path).await {
            let mime = mime_guess::from_path(&abs_path)
                .first_or_octet_stream()
                .to_string();
            return (
                [
                    (header::CONTENT_TYPE, mime),
                    (header::CACHE_CONTROL, "public, max-age=86400".to_string()),
                ],
                bytes,
            )
                .into_response();
        }
        return StatusCode::NOT_FOUND.into_response();
    }

    if media_type != "video" {
        return StatusCode::NOT_FOUND.into_response();
    }

    let Ok(_permit) = state.thumb_sem.acquire().await else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };

    let thumb_clone = thumb.clone();
    let generated = tokio::task::spawn_blocking(move || {
        generate_video_thumbnail(&abs_path, &thumb_clone, duration_sec)
    })
    .await
    .unwrap_or(false);

    if generated {
        if let Ok(bytes) = tokio::fs::read(&thumb).await {
            return (
                [
                    (header::CONTENT_TYPE, "image/jpeg"),
                    (header::CACHE_CONTROL, "public, max-age=86400"),
                ],
                bytes,
            )
                .into_response();
        }
    }
    StatusCode::NOT_FOUND.into_response()
}

/// Read-only streaming media endpoint with HTTP Range support for seeking
pub(super) async fn api_stream(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
    headers: HeaderMap,
) -> Response {
    let abs_path = {
        let db = state.db.lock().unwrap();
        match db.get_file_abs_path(id) {
            Ok(Some(p)) => p,
            Ok(None) => return StatusCode::NOT_FOUND.into_response(),
            Err(e) => return err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
        }
    };

    let Ok(mut file) = tokio::fs::File::open(&abs_path).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(meta) = file.metadata().await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let file_size = meta.len();
    let mime = mime_guess::from_path(&abs_path)
        .first_or_octet_stream()
        .to_string();

    if let Some(range_val) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        if let Some((start, end)) = parse_http_range(range_val, file_size) {
            let chunk_len = end - start + 1;
            if file.seek(std::io::SeekFrom::Start(start)).await.is_err() {
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
            let stream = ReaderStream::new(file.take(chunk_len));
            let mut resp = Response::new(Body::from_stream(stream));
            *resp.status_mut() = StatusCode::PARTIAL_CONTENT;
            let rh = resp.headers_mut();
            rh.insert(header::CONTENT_TYPE, HeaderValue::from_str(&mime).unwrap());
            rh.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
            rh.insert(
                header::CONTENT_LENGTH,
                HeaderValue::from_str(&chunk_len.to_string()).unwrap(),
            );
            rh.insert(
                header::CONTENT_RANGE,
                HeaderValue::from_str(&format!("bytes {}-{}/{}", start, end, file_size)).unwrap(),
            );
            return resp;
        }
    }

    let stream = ReaderStream::new(file);
    let mut resp = Response::new(Body::from_stream(stream));
    let rh = resp.headers_mut();
    rh.insert(header::CONTENT_TYPE, HeaderValue::from_str(&mime).unwrap());
    rh.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    rh.insert(
        header::CONTENT_LENGTH,
        HeaderValue::from_str(&file_size.to_string()).unwrap(),
    );
    resp
}

fn parse_http_range(header_val: &str, file_size: u64) -> Option<(u64, u64)> {
    if file_size == 0 {
        return None;
    }
    let range = header_val.strip_prefix("bytes=")?;
    let first = range.split(',').next()?.trim();
    let (s_str, e_str) = first.split_once('-')?;
    if s_str.is_empty() {
        let suffix: u64 = e_str.parse().ok()?;
        let start = file_size.saturating_sub(suffix);
        return Some((start, file_size - 1));
    }
    let start: u64 = s_str.parse().ok()?;
    if start >= file_size {
        return None;
    }
    let end = if e_str.is_empty() {
        file_size - 1
    } else {
        e_str.parse::<u64>().ok()?.min(file_size - 1)
    };
    if start > end {
        return None;
    }
    Some((start, end))
}
