use super::{AppState, err_response};
use crate::db::{FileFilter, InheritedTagActionRequest};
use crate::opener::{open_with_system, reveal_in_explorer};
use axum::Json;
use axum::extract::{ConnectInfo, Path as AxumPath, RawQuery, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use std::net::SocketAddr;

/// System open / reveal actions run on the host machine, so they only make sense
/// when the browser itself is on the host (loopback peer).
fn is_loopback_peer(peer: &SocketAddr) -> bool {
    peer.ip().to_canonical().is_loopback()
}

fn local_only_response() -> Response {
    err_response(
        StatusCode::FORBIDDEN,
        "Opening files on the host is only available from the local machine",
    )
}

pub(super) fn parse_root_id_query(raw_q: Option<&str>) -> Option<i64> {
    let q = raw_q?;
    for pair in q.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if percent_decode(k) == "root_id" {
                if let Ok(id) = percent_decode(v).trim().parse::<i64>() {
                    return Some(id);
                }
            }
        }
    }
    None
}

pub(super) async fn api_list_folders(
    State(state): State<AppState>,
    RawQuery(raw_q): RawQuery,
) -> Response {
    let root_id = parse_root_id_query(raw_q.as_deref());
    let db_arc = state.db.clone();
    match tokio::task::spawn_blocking(move || db_arc.lock().unwrap().list_folder_tree(root_id))
        .await
    {
        Ok(Ok(tree)) => Json(tree).into_response(),
        Ok(Err(e)) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Deserialize)]
pub(super) struct SeriesRequest {
    is_series: bool,
}

pub(super) async fn api_set_folder_series(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
    Json(req): Json<SeriesRequest>,
) -> Response {
    let db = state.db.lock().unwrap();
    match db.set_folder_series(id, req.is_series) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => err_response(StatusCode::BAD_REQUEST, e),
    }
}

pub(super) async fn api_set_children_series(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
    Json(req): Json<SeriesRequest>,
) -> Response {
    let db = state.db.lock().unwrap();
    match db.set_children_series(id, req.is_series) {
        Ok(updated) => Json(serde_json::json!({ "updated": updated })).into_response(),
        Err(e) => err_response(StatusCode::BAD_REQUEST, e),
    }
}

#[derive(Deserialize)]
pub(super) struct TagsPayload {
    tags: Vec<String>,
    #[serde(default = "default_manual")]
    source: String,
}

fn default_manual() -> String {
    "manual".to_string()
}

pub(super) async fn api_add_folder_tags(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
    Json(req): Json<TagsPayload>,
) -> Response {
    let db = state.db.lock().unwrap();
    match db.add_folder_tags(id, &req.tags, &req.source) {
        Ok(ids) => Json(serde_json::json!({ "added_tag_ids": ids })).into_response(),
        Err(e) => err_response(StatusCode::BAD_REQUEST, e),
    }
}

pub(super) async fn api_remove_folder_tag(
    State(state): State<AppState>,
    AxumPath((id, tag_id)): AxumPath<(i64, i64)>,
) -> Response {
    let db = state.db.lock().unwrap();
    match db.remove_folder_tag_by_id(id, tag_id) {
        Ok(()) => {
            let _ = db.delete_unused_tags();
            StatusCode::NO_CONTENT.into_response()
        }
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

pub(super) async fn api_list_tags(
    State(state): State<AppState>,
    RawQuery(raw_q): RawQuery,
) -> Response {
    let root_id = parse_root_id_query(raw_q.as_deref());
    let db_arc = state.db.clone();
    match tokio::task::spawn_blocking(move || {
        db_arc.lock().unwrap().list_tags_with_counts(root_id)
    })
    .await
    {
        Ok(Ok(list)) => Json(list).into_response(),
        Ok(Err(e)) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

pub(super) async fn api_browse(
    State(state): State<AppState>,
    RawQuery(raw_q): RawQuery,
) -> Response {
    let filter = parse_browse_query(raw_q.as_deref().unwrap_or(""));
    let db_arc = state.db.clone();
    let thumbs_dir = state.paths.thumbs_dir.clone();
    match tokio::task::spawn_blocking(move || db_arc.lock().unwrap().browse(&filter, &thumbs_dir))
        .await
    {
        Ok(Ok(res)) => Json(res).into_response(),
        Ok(Err(e)) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

fn parse_browse_query(raw: &str) -> FileFilter {
    let mut filter = FileFilter::default();
    for pair in raw.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let key = percent_decode(k);
        let val = percent_decode(v);
        match key.as_str() {
            "root_id" => filter.root_id = val.parse().ok(),
            "folder_id" => filter.folder_id = val.parse().ok(),
            "recursive" => filter.recursive = val == "1" || val.eq_ignore_ascii_case("true"),
            "q" | "query" => {
                if !val.trim().is_empty() {
                    filter.query = Some(val);
                }
            }
            "tag" => {
                if !val.trim().is_empty() {
                    filter.tags_all.push(val);
                }
            }
            "no_tag" | "exclude" => {
                if !val.trim().is_empty() {
                    filter.tags_exclude.push(val);
                }
            }
            "dim" | "has_dim" => {
                if !val.trim().is_empty() {
                    filter.has_dims.push(val);
                }
            }
            "no_dim" | "missing_dim" => {
                if !val.trim().is_empty() {
                    filter.missing_dims.push(val);
                }
            }
            "untagged" => filter.untagged_only = val == "1" || val.eq_ignore_ascii_case("true"),
            "min_duration" | "min_dur" => {
                filter.min_duration_sec = val
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite() && *v >= 0.0);
            }
            "max_duration" | "max_dur" => {
                filter.max_duration_sec = val
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite() && *v >= 0.0);
            }
            "collapse_series" => {
                filter.collapse_series = val == "1" || val.eq_ignore_ascii_case("true")
            }
            "sort_by" => {
                if !val.is_empty() {
                    filter.sort_by = Some(val);
                }
            }
            "sort_dir" => {
                if val == "asc" || val == "desc" {
                    filter.sort_dir = Some(val);
                }
            }
            "limit" => filter.limit = val.parse().ok(),
            _ => {}
        }
    }
    filter
}

pub(super) fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
        } else if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
            out.push(bytes[i]);
            i += 1;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub(super) async fn api_get_file(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
) -> Response {
    let db = state.db.lock().unwrap();
    match db.get_file_by_id(id, &state.paths.thumbs_dir) {
        Ok(Some(file)) => Json(file).into_response(),
        Ok(None) => err_response(StatusCode::NOT_FOUND, "File not found"),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

pub(super) async fn api_add_file_tags(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
    Json(req): Json<TagsPayload>,
) -> Response {
    let db = state.db.lock().unwrap();
    match db.add_file_tags(id, &req.tags, &req.source) {
        Ok(ids) => Json(serde_json::json!({ "added_tag_ids": ids })).into_response(),
        Err(e) => err_response(StatusCode::BAD_REQUEST, e),
    }
}

pub(super) async fn api_remove_file_tag(
    State(state): State<AppState>,
    AxumPath((id, tag_id)): AxumPath<(i64, i64)>,
) -> Response {
    let db = state.db.lock().unwrap();
    match db.remove_file_tag_by_id(id, tag_id) {
        Ok(()) => {
            let _ = db.delete_unused_tags();
            StatusCode::NO_CONTENT.into_response()
        }
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

pub(super) async fn api_inherited_tag_action(
    State(state): State<AppState>,
    Json(req): Json<InheritedTagActionRequest>,
) -> Response {
    let db_arc = state.db.clone();
    let result = tokio::task::spawn_blocking(move || {
        let mut db = db_arc.lock().unwrap();
        db.apply_inherited_tag_action(&req)
    })
    .await;
    match result {
        Ok(Ok(res)) => Json(res).into_response(),
        Ok(Err(e)) => err_response(StatusCode::BAD_REQUEST, e),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

pub(super) async fn api_open_file(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    AxumPath(id): AxumPath<i64>,
) -> Response {
    if !is_loopback_peer(&peer) {
        return local_only_response();
    }
    let abs = {
        let db = state.db.lock().unwrap();
        db.get_file_abs_path(id)
    };
    match abs {
        Ok(Some(path)) => match open_with_system(&path) {
            Ok(()) => StatusCode::NO_CONTENT.into_response(),
            Err(e) => err_response(StatusCode::BAD_REQUEST, e),
        },
        Ok(None) => err_response(StatusCode::NOT_FOUND, "File not found"),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

pub(super) async fn api_reveal_file(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    AxumPath(id): AxumPath<i64>,
) -> Response {
    if !is_loopback_peer(&peer) {
        return local_only_response();
    }
    let abs = {
        let db = state.db.lock().unwrap();
        db.get_file_abs_path(id)
    };
    match abs {
        Ok(Some(path)) => match reveal_in_explorer(&path) {
            Ok(()) => StatusCode::NO_CONTENT.into_response(),
            Err(e) => err_response(StatusCode::BAD_REQUEST, e),
        },
        Ok(None) => err_response(StatusCode::NOT_FOUND, "File not found"),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

pub(super) async fn api_reveal_folder(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    AxumPath(id): AxumPath<i64>,
) -> Response {
    if !is_loopback_peer(&peer) {
        return local_only_response();
    }
    let abs = {
        let db = state.db.lock().unwrap();
        db.get_folder_abs_path(id)
    };
    match abs {
        Ok(Some(path)) => match reveal_in_explorer(&path) {
            Ok(()) => StatusCode::NO_CONTENT.into_response(),
            Err(e) => err_response(StatusCode::BAD_REQUEST, e),
        },
        Ok(None) => err_response(StatusCode::NOT_FOUND, "Folder not found"),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[cfg(test)]
mod tests {
    use super::parse_browse_query;

    #[test]
    fn parse_browse_query_handles_duration_bounds() {
        let f = parse_browse_query("min_duration=300&max_duration=1800&collapse_series=1");
        assert_eq!(f.min_duration_sec, Some(300.0));
        assert_eq!(f.max_duration_sec, Some(1800.0));
        assert!(f.collapse_series);

        let f_short = parse_browse_query("min_dur=45.5&max_dur=90");
        assert_eq!(f_short.min_duration_sec, Some(45.5));
        assert_eq!(f_short.max_duration_sec, Some(90.0));

        let f_invalid = parse_browse_query("min_duration=-10&max_duration=NaN");
        assert_eq!(f_invalid.min_duration_sec, None);
        assert_eq!(f_invalid.max_duration_sec, None);
    }
}
