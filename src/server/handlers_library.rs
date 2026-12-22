use super::handlers_browse::{parse_root_id_query, percent_decode};
use super::network::{
    HOST_LAN, HOST_LOCAL, NetworkStatus, build_lan_urls, format_local_url, is_lan_accessible,
};
use super::{AppState, err_response};
use crate::db::{AppSettings, BatchOp, FixOptions};
use crate::scanner::{ScanOptions, ScanStatus, scan_directory};
use anyhow::Result;
use axum::Json;
use axum::extract::{Path as AxumPath, RawQuery, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::Ordering;

pub(super) async fn api_get_settings(State(state): State<AppState>) -> Response {
    let db = state.db.lock().unwrap();
    match db.get_settings() {
        Ok(s) => Json(s).into_response(),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

pub(super) async fn api_update_settings(
    State(state): State<AppState>,
    Json(req): Json<AppSettings>,
) -> Response {
    let updated = {
        let db = state.db.lock().unwrap();
        match db.update_settings(&req) {
            Ok(s) => s,
            Err(e) => return err_response(StatusCode::BAD_REQUEST, e),
        }
    };

    let mut trigger_rebind = false;
    {
        let mut net = state.network.lock().unwrap();
        if net.host_override.is_none() {
            let target_host = if updated.lan_share {
                HOST_LAN.to_string()
            } else {
                HOST_LOCAL.to_string()
            };
            if target_host != net.desired_host || target_host != net.listening_host {
                net.desired_host = target_host.clone();
                net.switching = true;
                net.last_error = None;
                let _ = state.rebind_tx.send(target_host);
                trigger_rebind = true;
            }
        }
    }

    let mut resp = Json(updated).into_response();
    if trigger_rebind {
        resp.headers_mut()
            .insert(header::CONNECTION, HeaderValue::from_static("close"));
    }
    resp
}

pub(super) async fn api_get_network(State(state): State<AppState>) -> Response {
    let lan_share = {
        let db = state.db.lock().unwrap();
        db.get_settings().map(|s| s.lan_share).unwrap_or(false)
    };
    let (listening_host, port, host_override, switching, last_error) = {
        let net = state.network.lock().unwrap();
        (
            net.listening_host.clone(),
            net.port,
            net.host_override.clone(),
            net.switching,
            net.last_error.clone(),
        )
    };
    let lan_accessible = is_lan_accessible(&listening_host);
    let local_url = format_local_url(&listening_host, port);
    let lan_urls = build_lan_urls(&listening_host, port);
    Json(NetworkStatus {
        lan_share,
        lan_accessible,
        listening_host,
        port,
        host_override,
        local_url,
        lan_urls,
        switching,
        last_error,
    })
    .into_response()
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

pub(super) async fn api_list_system_dirs(RawQuery(raw_q): RawQuery) -> Response {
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

pub(super) async fn api_stats(
    State(state): State<AppState>,
    RawQuery(raw_q): RawQuery,
) -> Response {
    let root_id = parse_root_id_query(raw_q.as_deref());
    let db_arc = state.db.clone();
    match tokio::task::spawn_blocking(move || db_arc.lock().unwrap().stats(root_id)).await {
        Ok(Ok(s)) => Json(s).into_response(),
        Ok(Err(e)) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

pub(super) async fn api_list_roots(State(state): State<AppState>) -> Response {
    let db = state.db.lock().unwrap();
    match db.list_roots() {
        Ok(list) => Json(list).into_response(),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Deserialize)]
pub(super) struct ScanRequest {
    path: Option<String>,
    root_id: Option<i64>,
    #[serde(default)]
    compute_md5: bool,
    #[serde(default)]
    generate_thumbs: bool,
}

pub(super) async fn api_scan_status(State(state): State<AppState>) -> Response {
    let st = state.scan_status.lock().unwrap().clone();
    Json(st).into_response()
}

pub(super) async fn api_scan_cancel(State(state): State<AppState>) -> Response {
    state.scan_cancel.store(true, Ordering::Relaxed);
    let mut st = state.scan_status.lock().unwrap();
    if st.running {
        st.cancelling = true;
    }
    Json(st.clone()).into_response()
}

pub(super) async fn api_scan_root(
    State(state): State<AppState>,
    Json(req): Json<ScanRequest>,
) -> Response {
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
                return err_response(
                    StatusCode::BAD_REQUEST,
                    format!("Directory does not exist: {}", p),
                );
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
                Ok(roots) => (
                    roots.into_iter().map(|r| PathBuf::from(r.path)).collect(),
                    None,
                ),
                Err(e) => return err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
            }
        }
    };

    if targets.is_empty() {
        return err_response(
            StatusCode::BAD_REQUEST,
            "Please provide a directory path to scan",
        );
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
pub(super) struct UpdateRootRequest {
    name: Option<String>,
    auto_aspect: Option<bool>,
    dim_order: Option<Vec<String>>,
}

pub(super) async fn api_update_root(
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
pub(super) struct UpsertRuleRequest {
    dimension: String,
    #[serde(default)]
    required: bool,
    #[serde(default)]
    single: bool,
    #[serde(default)]
    allowed_values: Vec<String>,
}

pub(super) async fn api_list_root_rules(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
) -> Response {
    let db = state.db.lock().unwrap();
    match db.list_root_rules(Some(id)) {
        Ok(list) => Json(list).into_response(),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

pub(super) async fn api_upsert_root_rule(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
    Json(req): Json<UpsertRuleRequest>,
) -> Response {
    let db = state.db.lock().unwrap();
    match db.upsert_root_rule(
        id,
        &req.dimension,
        req.required,
        req.single,
        &req.allowed_values,
    ) {
        Ok(rule) => Json(rule).into_response(),
        Err(e) => err_response(StatusCode::BAD_REQUEST, e),
    }
}

pub(super) async fn api_delete_root_rule(
    State(state): State<AppState>,
    AxumPath((id, dimension)): AxumPath<(i64, String)>,
) -> Response {
    let db = state.db.lock().unwrap();
    match db.delete_root_rule(id, &dimension) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

pub(super) async fn api_check_library(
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

#[derive(Deserialize)]
pub(super) struct FixRequest {
    root_id: Option<i64>,
    #[serde(default = "default_true_req")]
    prune_missing: bool,
    #[serde(default = "default_true_req")]
    remove_redundant: bool,
    #[serde(default)]
    verify_disk: bool,
}

fn default_true_req() -> bool {
    true
}

pub(super) async fn api_fix_library(
    State(state): State<AppState>,
    Json(req): Json<FixRequest>,
) -> Response {
    let db_arc = state.db.clone();
    let thumbs_dir = state.paths.thumbs_dir.clone();
    let opts = FixOptions {
        prune_missing: req.prune_missing,
        remove_redundant: req.remove_redundant,
        verify_disk: req.verify_disk,
    };
    let root_id = req.root_id;
    let result = tokio::task::spawn_blocking(move || {
        let mut db = db_arc.lock().unwrap();
        db.fix_library(root_id, opts, Some(&thumbs_dir))
    })
    .await;
    match result {
        Ok(Ok(report)) => Json(report).into_response(),
        Ok(Err(e)) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

pub(super) async fn api_apply_batch(
    State(state): State<AppState>,
    Json(batch): Json<BatchOp>,
) -> Response {
    let db_arc = state.db.clone();
    let result = tokio::task::spawn_blocking(move || {
        let mut db = db_arc.lock().unwrap();
        db.apply_batch(&batch)
    })
    .await;
    match result {
        Ok(Ok(res)) => Json(res).into_response(),
        Ok(Err(e)) => err_response(StatusCode::BAD_REQUEST, e),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Deserialize)]
pub(super) struct RenameRootTagRequest {
    name: String,
}

pub(super) async fn api_rename_root_tag(
    State(state): State<AppState>,
    AxumPath((root_id, tag_id)): AxumPath<(i64, i64)>,
    Json(req): Json<RenameRootTagRequest>,
) -> Response {
    let db_arc = state.db.clone();
    let new_name = req.name;
    let result = tokio::task::spawn_blocking(move || {
        let mut db = db_arc.lock().unwrap();
        db.rename_root_tag(root_id, tag_id, &new_name)
    })
    .await;
    match result {
        Ok(Ok(res)) => Json(res).into_response(),
        Ok(Err(e)) => err_response(StatusCode::BAD_REQUEST, e),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

pub(super) async fn api_delete_root_tag(
    State(state): State<AppState>,
    AxumPath((root_id, tag_id)): AxumPath<(i64, i64)>,
) -> Response {
    let db_arc = state.db.clone();
    let result = tokio::task::spawn_blocking(move || {
        let mut db = db_arc.lock().unwrap();
        db.delete_root_tag(root_id, tag_id)
    })
    .await;
    match result {
        Ok(Ok(res)) => Json(res).into_response(),
        Ok(Err(e)) => err_response(StatusCode::BAD_REQUEST, e),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

pub(super) async fn api_delete_root(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
) -> Response {
    let db = state.db.lock().unwrap();
    match db.remove_root(id) {
        Ok(()) => {
            let _ = db.delete_unused_tags();
            StatusCode::NO_CONTENT.into_response()
        }
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}
