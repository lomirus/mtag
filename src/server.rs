use crate::config::AppPaths;
use crate::db::{AppSettings, Database, FileFilter};
use crate::media::generate_video_thumbnail;
use crate::opener::{open_with_system, reveal_in_explorer};
use crate::scanner::{ScanOptions, ScanStatus, scan_directory};
use anyhow::Result;
use axum::body::Body;
use axum::extract::{Path as AxumPath, RawQuery, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use rust_embed::Embed;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::sync::Semaphore;
use tokio_util::io::ReaderStream;

#[derive(Embed)]
#[folder = "web/"]
struct WebAssets;

#[derive(Clone)]
struct AppState {
    db: Arc<Mutex<Database>>,
    paths: AppPaths,
    scan_status: Arc<Mutex<ScanStatus>>,
    scan_cancel: Arc<AtomicBool>,
    thumb_sem: Arc<Semaphore>,
}

#[derive(Serialize)]
struct ApiErrorBody {
    error: String,
}

fn err_response(status: StatusCode, msg: impl ToString) -> Response {
    (status, Json(ApiErrorBody { error: msg.to_string() })).into_response()
}

pub async fn run_server(
    paths: AppPaths,
    host: &str,
    port: Option<u16>,
    auto_open: bool,
) -> Result<()> {
    let db = Database::open(&paths.db_path)?;
    let data_dir_display = paths.data_dir.display().to_string();
    let state = AppState {
        db: Arc::new(Mutex::new(db)),
        paths,
        scan_status: Arc::new(Mutex::new(ScanStatus::default())),
        scan_cancel: Arc::new(AtomicBool::new(false)),
        thumb_sem: Arc::new(Semaphore::new(2)),
    };

    let app = Router::new()
        // Settings & stats & roots & background scan
        .route("/api/settings", get(api_get_settings).put(api_update_settings))
        .route("/api/system/dirs", get(api_list_system_dirs))
        .route("/api/stats", get(api_stats))
        .route("/api/roots", get(api_list_roots))
        .route("/api/roots/scan", post(api_scan_root))
        .route("/api/scan/status", get(api_scan_status))
        .route("/api/scan/cancel", post(api_scan_cancel))
        .route("/api/roots/{id}", delete(api_delete_root).patch(api_update_root))
        .route(
            "/api/roots/{id}/rules",
            get(api_list_root_rules).put(api_upsert_root_rule),
        )
        .route(
            "/api/roots/{id}/rules/{dimension}",
            delete(api_delete_root_rule),
        )
        .route("/api/check", get(api_check_library))
        // Folders & series & folder tags
        .route("/api/folders", get(api_list_folders))
        .route("/api/folders/{id}/series", post(api_set_folder_series))
        .route(
            "/api/folders/{id}/children-series",
            post(api_set_children_series),
        )
        .route("/api/folders/{id}/tags", post(api_add_folder_tags))
        .route("/api/folders/{id}/tags/{tag_id}", delete(api_remove_folder_tag))
        .route("/api/folders/{id}/reveal", post(api_reveal_folder))
        // 标签 & 浏览 & 文件操作
        .route("/api/tags", get(api_list_tags))
        .route("/api/browse", get(api_browse))
        .route("/api/files/{id}", get(api_get_file))
        .route("/api/files/{id}/tags", post(api_add_file_tags))
        .route("/api/files/{id}/tags/{tag_id}", delete(api_remove_file_tag))
        .route("/api/files/{id}/open", post(api_open_file))
        .route("/api/files/{id}/reveal", post(api_reveal_file))
        // 缩略图 & 流式播放
        .route("/api/thumbs/{id}", get(api_thumb))
        .route("/api/stream/{id}", get(api_stream))
        // 内嵌静态前端
        .route("/", get(serve_index))
        .route("/{*path}", get(serve_static))
        .with_state(state);

    let (listener, bound_port) = match port {
        Some(p) => {
            let addr = format!("{}:{}", host, p);
            let l = tokio::net::TcpListener::bind(&addr)
                .await
                .map_err(|e| anyhow::anyhow!("Failed to bind {} (port may already be in use): {}", addr, e))?;
            (l, p)
        }
        None => {
            let mut found = None;
            for p in 18470u16..18500u16 {
                let addr = format!("{}:{}", host, p);
                if let Ok(l) = tokio::net::TcpListener::bind(&addr).await {
                    found = Some((l, p));
                    break;
                }
            }
            match found {
                Some(pair) => pair,
                None => {
                    let l = tokio::net::TcpListener::bind(format!("{}:0", host)).await?;
                    let p = l.local_addr()?.port();
                    (l, p)
                }
            }
        }
    };

    let url = format!("http://{}:{}", host, bound_port);
    println!("mtag server listening on {}", url);
    println!("Data directory: {}", data_dir_display);
    println!("Press Ctrl+C to stop.");

    if auto_open {
        let _ = open_url(&url);
    }

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
}

fn open_url(url: &str) -> Result<()> {
    #[cfg(windows)]
    {
        std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn()?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(url).spawn()?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open").arg(url).spawn()?;
    }
    Ok(())
}

async fn serve_index() -> Response {
    serve_embedded("index.html")
}

async fn serve_static(AxumPath(path): AxumPath<String>) -> Response {
    let trimmed = path.trim_start_matches('/');
    if trimmed.is_empty() {
        return serve_embedded("index.html");
    }
    serve_embedded(trimmed)
}

fn serve_embedded(path: &str) -> Response {
    match WebAssets::get(path) {
        Some(content) => {
            let mime = mime_guess::from_path(path).first_or_octet_stream();
            (
                [(header::CONTENT_TYPE, mime.as_ref().to_string())],
                content.data.into_owned(),
            )
                .into_response()
        }
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn api_get_settings(State(state): State<AppState>) -> Response {
    let db = state.db.lock().unwrap();
    match db.get_settings() {
        Ok(s) => Json(s).into_response(),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn api_update_settings(
    State(state): State<AppState>,
    Json(req): Json<AppSettings>,
) -> Response {
    let db = state.db.lock().unwrap();
    match db.update_settings(&req) {
        Ok(updated) => Json(updated).into_response(),
        Err(e) => err_response(StatusCode::BAD_REQUEST, e),
    }
}

#[derive(Serialize)]
struct DirBrowseEntry {
    name: String,
    path: String,
    kind: &'static str, // "drive" | "dir"
}

#[derive(Serialize)]
struct DirBrowseResponse {
    current: String,
    parent: Option<String>,
    entries: Vec<DirBrowseEntry>,
}

async fn api_list_system_dirs(RawQuery(raw_q): RawQuery) -> Response {
    let mut target = String::new();
    if let Some(q) = raw_q {
        for pair in q.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                if percent_decode(k) == "path" {
                    target = percent_decode(v).trim().to_string();
                }
            }
        }
    }

    let result = tokio::task::spawn_blocking(move || list_os_dirs(&target)).await;
    match result {
        Ok(Ok(resp)) => Json(resp).into_response(),
        Ok(Err(e)) => err_response(StatusCode::BAD_REQUEST, e),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

fn list_os_dirs(target: &str) -> Result<DirBrowseResponse> {
    if target.is_empty() {
        let mut entries = Vec::new();
        #[cfg(windows)]
        {
            for letter in b'A'..=b'Z' {
                let drive = format!("{}:\\", letter as char);
                if std::path::Path::new(&drive).exists() {
                    entries.push(DirBrowseEntry {
                        name: drive.clone(),
                        path: drive,
                        kind: "drive",
                    });
                }
            }
        }
        #[cfg(not(windows))]
        {
            if let Some(home) = std::env::var_os("HOME") {
                let h = PathBuf::from(home).to_string_lossy().to_string();
                entries.push(DirBrowseEntry {
                    name: format!("Home ({})", h),
                    path: h,
                    kind: "drive",
                });
            }
            entries.push(DirBrowseEntry {
                name: "/".to_string(),
                path: "/".to_string(),
                kind: "drive",
            });
        }
        return Ok(DirBrowseResponse {
            current: String::new(),
            parent: None,
            entries,
        });
    }

    let dir_path = PathBuf::from(target);
    if !dir_path.is_dir() {
        return Err(anyhow::anyhow!("Directory does not exist: {}", target));
    }

    let current = crate::config::normalize_abs_path(&dir_path)
        .unwrap_or_else(|_| dir_path.to_string_lossy().to_string());
    let cur_path = std::path::Path::new(&current);
    let parent = match cur_path.parent() {
        Some(p) if !p.as_os_str().is_empty() && p != cur_path => {
            Some(p.to_string_lossy().to_string())
        }
        _ => Some(String::new()), // Return to drives/roots list
    };

    let mut entries = Vec::new();
    let rd = std::fs::read_dir(cur_path)
        .map_err(|e| anyhow::anyhow!("Cannot read directory '{}': {}", current, e))?;
    for entry in rd.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.')
            || name.eq_ignore_ascii_case("$RECYCLE.BIN")
            || name.eq_ignore_ascii_case("System Volume Information")
            || name.eq_ignore_ascii_case("Recovery")
        {
            continue;
        }
        entries.push(DirBrowseEntry {
            name,
            path: entry.path().to_string_lossy().to_string(),
            kind: "dir",
        });
    }
    entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

    Ok(DirBrowseResponse {
        current,
        parent,
        entries,
    })
}

fn parse_root_id_query(raw_q: Option<&str>) -> Option<i64> {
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

async fn api_stats(State(state): State<AppState>, RawQuery(raw_q): RawQuery) -> Response {
    let root_id = parse_root_id_query(raw_q.as_deref());
    let db_arc = state.db.clone();
    match tokio::task::spawn_blocking(move || db_arc.lock().unwrap().stats(root_id)).await {
        Ok(Ok(s)) => Json(s).into_response(),
        Ok(Err(e)) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn api_list_roots(State(state): State<AppState>) -> Response {
    let db = state.db.lock().unwrap();
    match db.list_roots() {
        Ok(list) => Json(list).into_response(),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Deserialize)]
struct ScanRequest {
    path: Option<String>,
    root_id: Option<i64>,
    #[serde(default)]
    compute_md5: bool,
    #[serde(default)]
    generate_thumbs: bool,
}

async fn api_scan_status(State(state): State<AppState>) -> Response {
    let st = state.scan_status.lock().unwrap().clone();
    Json(st).into_response()
}

async fn api_scan_cancel(State(state): State<AppState>) -> Response {
    state.scan_cancel.store(true, Ordering::Relaxed);
    let mut st = state.scan_status.lock().unwrap();
    if st.running {
        st.cancelling = true;
    }
    Json(st.clone()).into_response()
}

async fn api_scan_root(State(state): State<AppState>, Json(req): Json<ScanRequest>) -> Response {
    // Reject concurrent scan jobs cleanly
    {
        let st = state.scan_status.lock().unwrap();
        if st.running {
            return err_response(StatusCode::CONFLICT, "A scan is already in progress");
        }
    }

    let opts = ScanOptions {
        compute_md5: req.compute_md5,
        generate_thumbs: req.generate_thumbs,
    };

    let (targets, started_root_id): (Vec<PathBuf>, Option<i64>) = {
        let db = state.db.lock().unwrap();
        if let Some(p) = req.path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let pb = PathBuf::from(p);
            if !pb.is_dir() {
                return err_response(StatusCode::BAD_REQUEST, format!("Directory does not exist: {}", p));
            }
            let abs = crate::config::normalize_abs_path(&pb)
                .unwrap_or_else(|_| pb.to_string_lossy().to_string());
            let rid = match db.add_or_get_root(&abs, None) {
                Ok(root) => Some(root.id),
                Err(e) => return err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
            };
            (vec![pb], rid)
        } else if let Some(rid) = req.root_id {
            match db.get_root(rid) {
                Ok(Some(r)) => {
                    let pb = PathBuf::from(&r.path);
                    if !pb.is_dir() {
                        return err_response(
                            StatusCode::BAD_REQUEST,
                            format!("Directory does not exist: {}", r.path),
                        );
                    }
                    (vec![pb], Some(rid))
                }
                Ok(None) => return err_response(StatusCode::NOT_FOUND, "Root directory not found"),
                Err(e) => return err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
            }
        } else {
            match db.list_roots() {
                Ok(roots) => (roots.into_iter().map(|r| PathBuf::from(r.path)).collect(), None),
                Err(e) => return err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
            }
        }
    };

    if targets.is_empty() {
        return err_response(StatusCode::BAD_REQUEST, "Please provide a directory path to scan");
    }

    state.scan_cancel.store(false, Ordering::Relaxed);
    let initial_status = {
        let mut st = state.scan_status.lock().unwrap();
        *st = ScanStatus {
            running: true,
            root_id: started_root_id,
            ..Default::default()
        };
        st.clone()
    };

    let db_arc = state.db.clone();
    let thumbs_dir = state.paths.thumbs_dir.clone();
    let cancel_arc = state.scan_cancel.clone();
    let status_arc = state.scan_status.clone();

    tokio::task::spawn_blocking(move || {
        for dir in targets {
            if cancel_arc.load(Ordering::Relaxed) {
                let mut st = status_arc.lock().unwrap();
                st.cancelled = true;
                break;
            }
            match scan_directory(
                &db_arc,
                &dir,
                &thumbs_dir,
                opts,
                &cancel_arc,
                Some(&status_arc),
            ) {
                Ok(rep) => {
                    if rep.cancelled {
                        let mut st = status_arc.lock().unwrap();
                        st.cancelled = true;
                        break;
                    }
                }
                Err(e) => {
                    let mut st = status_arc.lock().unwrap();
                    st.error = Some(e.to_string());
                    break;
                }
            }
        }
        let mut st = status_arc.lock().unwrap();
        st.running = false;
        st.cancelling = false;
        st.current_file.clear();
    });

    (StatusCode::ACCEPTED, Json(initial_status)).into_response()
}

#[derive(Deserialize)]
struct UpdateRootRequest {
    name: Option<String>,
    auto_aspect: Option<bool>,
    dim_order: Option<Vec<String>>,
}

async fn api_update_root(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
    Json(req): Json<UpdateRootRequest>,
) -> Response {
    let db = state.db.lock().unwrap();
    match db.update_root(
        id,
        req.name.as_deref(),
        req.auto_aspect,
        req.dim_order.as_deref(),
    ) {
        Ok(updated) => Json(updated).into_response(),
        Err(e) => err_response(StatusCode::BAD_REQUEST, e),
    }
}

#[derive(Deserialize)]
struct UpsertRuleRequest {
    dimension: String,
    #[serde(default)]
    required: bool,
    #[serde(default)]
    single: bool,
    #[serde(default)]
    allowed_values: Vec<String>,
}

async fn api_list_root_rules(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
) -> Response {
    let db = state.db.lock().unwrap();
    match db.list_root_rules(Some(id)) {
        Ok(list) => Json(list).into_response(),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn api_upsert_root_rule(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
    Json(req): Json<UpsertRuleRequest>,
) -> Response {
    let db = state.db.lock().unwrap();
    match db.upsert_root_rule(id, &req.dimension, req.required, req.single, &req.allowed_values) {
        Ok(rule) => Json(rule).into_response(),
        Err(e) => err_response(StatusCode::BAD_REQUEST, e),
    }
}

async fn api_delete_root_rule(
    State(state): State<AppState>,
    AxumPath((id, dimension)): AxumPath<(i64, String)>,
) -> Response {
    let db = state.db.lock().unwrap();
    match db.delete_root_rule(id, &dimension) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn api_check_library(
    State(state): State<AppState>,
    RawQuery(raw_q): RawQuery,
) -> Response {
    let mut root_id: Option<i64> = None;
    let mut verify_disk = false;
    if let Some(q) = raw_q {
        for pair in q.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                let key = percent_decode(k);
                let val = percent_decode(v);
                match key.as_str() {
                    "root_id" => root_id = val.trim().parse().ok(),
                    "verify_disk" => verify_disk = val == "1" || val.eq_ignore_ascii_case("true"),
                    _ => {}
                }
            }
        }
    }
    let db_arc = state.db.clone();
    let result = tokio::task::spawn_blocking(move || {
        let db = db_arc.lock().unwrap();
        db.check_library(root_id, verify_disk)
    })
    .await;
    match result {
        Ok(Ok(report)) => Json(report).into_response(),
        Ok(Err(e)) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn api_delete_root(State(state): State<AppState>, AxumPath(id): AxumPath<i64>) -> Response {
    let db = state.db.lock().unwrap();
    match db.remove_root(id) {
        Ok(()) => {
            let _ = db.delete_unused_tags();
            StatusCode::NO_CONTENT.into_response()
        }
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn api_list_folders(State(state): State<AppState>, RawQuery(raw_q): RawQuery) -> Response {
    let root_id = parse_root_id_query(raw_q.as_deref());
    let db_arc = state.db.clone();
    match tokio::task::spawn_blocking(move || db_arc.lock().unwrap().list_folder_tree(root_id)).await {
        Ok(Ok(tree)) => Json(tree).into_response(),
        Ok(Err(e)) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Deserialize)]
struct SeriesRequest {
    is_series: bool,
}

async fn api_set_folder_series(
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

async fn api_set_children_series(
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
struct TagsPayload {
    tags: Vec<String>,
    #[serde(default = "default_manual")]
    source: String,
}

fn default_manual() -> String {
    "manual".to_string()
}

async fn api_add_folder_tags(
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

async fn api_remove_folder_tag(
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

async fn api_list_tags(State(state): State<AppState>, RawQuery(raw_q): RawQuery) -> Response {
    let root_id = parse_root_id_query(raw_q.as_deref());
    let db_arc = state.db.clone();
    match tokio::task::spawn_blocking(move || db_arc.lock().unwrap().list_tags_with_counts(root_id)).await {
        Ok(Ok(list)) => Json(list).into_response(),
        Ok(Err(e)) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn api_browse(State(state): State<AppState>, RawQuery(raw_q): RawQuery) -> Response {
    let filter = parse_browse_query(raw_q.as_deref().unwrap_or(""));
    let db_arc = state.db.clone();
    let thumbs_dir = state.paths.thumbs_dir.clone();
    match tokio::task::spawn_blocking(move || db_arc.lock().unwrap().browse(&filter, &thumbs_dir)).await {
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

fn percent_decode(input: &str) -> String {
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

async fn api_get_file(State(state): State<AppState>, AxumPath(id): AxumPath<i64>) -> Response {
    let db = state.db.lock().unwrap();
    match db.get_file_by_id(id, &state.paths.thumbs_dir) {
        Ok(Some(file)) => Json(file).into_response(),
        Ok(None) => err_response(StatusCode::NOT_FOUND, "File not found"),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn api_add_file_tags(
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

async fn api_remove_file_tag(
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

async fn api_open_file(State(state): State<AppState>, AxumPath(id): AxumPath<i64>) -> Response {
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

async fn api_reveal_file(State(state): State<AppState>, AxumPath(id): AxumPath<i64>) -> Response {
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

async fn api_reveal_folder(State(state): State<AppState>, AxumPath(id): AxumPath<i64>) -> Response {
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

async fn api_thumb(State(state): State<AppState>, AxumPath(id): AxumPath<i64>) -> Response {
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

/// 支持 HTTP Range 断点续传的只读流式媒体播放接口（可直接拖动视频进度条）
async fn api_stream(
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
