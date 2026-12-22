mod handlers_browse;
mod handlers_library;
mod media_stream;
mod network;

use crate::config::AppPaths;
use crate::db::Database;
use crate::scanner::ScanStatus;
use anyhow::Result;
use axum::extract::Path as AxumPath;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use rust_embed::Embed;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{Semaphore, watch};

use handlers_browse::{
    api_add_file_tags, api_add_folder_tags, api_browse, api_get_file, api_inherited_tag_action,
    api_list_folders, api_list_tags, api_open_file, api_remove_file_tag, api_remove_folder_tag,
    api_reveal_file, api_reveal_folder, api_set_children_series, api_set_folder_series,
};
use handlers_library::{
    api_apply_batch, api_check_library, api_delete_root, api_delete_root_rule,
    api_delete_root_tag, api_fix_library, api_get_network, api_get_settings, api_list_root_rules,
    api_list_roots, api_list_system_dirs, api_rename_root_tag, api_scan_cancel, api_scan_root,
    api_scan_status, api_stats, api_update_root, api_update_settings, api_upsert_root_rule,
};
use media_stream::{api_stream, api_thumb};
use network::{
    HOST_LAN, HOST_LOCAL, NetworkRuntime, bind_initial_listener, bind_with_retry, format_local_url,
    is_lan_accessible, print_listen_banner, print_rebind_banner,
};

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
    network: Arc<Mutex<NetworkRuntime>>,
    rebind_tx: watch::Sender<String>,
}

#[derive(Serialize)]
struct ApiErrorBody {
    error: String,
}

fn err_response(status: StatusCode, msg: impl ToString) -> Response {
    (
        status,
        Json(ApiErrorBody {
            error: msg.to_string(),
        }),
    )
        .into_response()
}

pub async fn run_server(
    paths: AppPaths,
    host: Option<&str>,
    port: Option<u16>,
    auto_open: bool,
) -> Result<()> {
    let db = Database::open(&paths.db_path)?;
    let initial_settings = db.get_settings()?;
    let data_dir_display = paths.data_dir.display().to_string();

    let host_override = host
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .map(str::to_string);
    let mut current_host = host_override.clone().unwrap_or_else(|| {
        if initial_settings.lan_share {
            HOST_LAN.to_string()
        } else {
            HOST_LOCAL.to_string()
        }
    });

    let (initial_listener, bound_port) = bind_initial_listener(&current_host, port).await?;

    let (rebind_tx, mut rebind_rx) = watch::channel(current_host.clone());
    let network = Arc::new(Mutex::new(NetworkRuntime {
        listening_host: current_host.clone(),
        desired_host: current_host.clone(),
        port: bound_port,
        host_override: host_override.clone(),
        switching: false,
        last_error: None,
    }));

    let state = AppState {
        db: Arc::new(Mutex::new(db)),
        paths,
        scan_status: Arc::new(Mutex::new(ScanStatus::default())),
        scan_cancel: Arc::new(AtomicBool::new(false)),
        thumb_sem: Arc::new(Semaphore::new(2)),
        network,
        rebind_tx,
    };

    let app = Router::new()
        // Settings & network & stats & roots & background scan
        .route("/api/settings", get(api_get_settings).put(api_update_settings))
        .route("/api/network", get(api_get_network))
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
        .route(
            "/api/roots/{id}/tags/{tag_id}",
            delete(api_delete_root_tag).patch(api_rename_root_tag),
        )
        .route("/api/check", get(api_check_library))
        .route("/api/check/fix", post(api_fix_library))
        .route("/api/batch", post(api_apply_batch))
        .route("/api/inherited-tag-action", post(api_inherited_tag_action))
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
        // Tags & browse & file actions
        .route("/api/tags", get(api_list_tags))
        .route("/api/browse", get(api_browse))
        .route("/api/files/{id}", get(api_get_file))
        .route("/api/files/{id}/tags", post(api_add_file_tags))
        .route("/api/files/{id}/tags/{tag_id}", delete(api_remove_file_tag))
        .route("/api/files/{id}/open", post(api_open_file))
        .route("/api/files/{id}/reveal", post(api_reveal_file))
        // Thumbnails & streaming
        .route("/api/thumbs/{id}", get(api_thumb))
        .route("/api/stream/{id}", get(api_stream))
        // Embedded static frontend
        .route("/", get(serve_index))
        .route("/{*path}", get(serve_static))
        .with_state(state.clone());

    let local_url = format_local_url(&current_host, bound_port);
    print_listen_banner(&current_host, bound_port);
    println!("Data directory: {}", data_dir_display);
    println!("Press Ctrl+C to stop.");

    if auto_open {
        let _ = open_url(&local_url);
    }

    let (ctrl_c_tx, ctrl_c_rx) = watch::channel(false);
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            let _ = ctrl_c_tx.send(true);
        }
    });

    let mut current_listener = Some(initial_listener);
    loop {
        if *ctrl_c_rx.borrow() {
            break;
        }

        let listener = match current_listener.take() {
            Some(l) => l,
            None => bind_with_retry(&current_host, bound_port).await?,
        };

        {
            let mut net = state.network.lock().unwrap();
            net.listening_host = current_host.clone();
            net.switching = false;
        }

        // Ensure `rebind_rx` has marked the current value as seen before cloning for this serve cycle.
        let _ = rebind_rx.borrow_and_update();
        let mut rx_rebind = rebind_rx.clone();
        let mut rx_ctrl_c = ctrl_c_rx.clone();
        let rebind_requested = Arc::new(AtomicBool::new(false));
        let rebind_requested_sig = rebind_requested.clone();
        let ctrl_c_triggered = Arc::new(AtomicBool::new(false));
        let ctrl_c_triggered_sig = ctrl_c_triggered.clone();
        let (force_abort_tx, mut force_abort_rx) = tokio::sync::oneshot::channel::<()>();

        let server_fut = axum::serve(
            listener,
            app.clone()
                .into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .with_graceful_shutdown(async move {
            tokio::select! {
                _ = rx_ctrl_c.changed() => {
                    ctrl_c_triggered_sig.store(true, Ordering::SeqCst);
                }
                res = rx_rebind.changed() => {
                    if res.is_ok() {
                        rebind_requested_sig.store(true, Ordering::SeqCst);
                        // Allow the PUT /api/settings response to flush cleanly, then abort
                        // any lingering long-lived stream connections so the port frees promptly.
                        tokio::spawn(async move {
                            tokio::time::sleep(std::time::Duration::from_millis(800)).await;
                            let _ = force_abort_tx.send(());
                        });
                    }
                }
            }
        });

        tokio::select! {
            res = server_fut => {
                if let Err(e) = res {
                    eprintln!("Server error: {}", e);
                }
            }
            _ = &mut force_abort_rx => {}
        }

        if ctrl_c_triggered.load(Ordering::SeqCst) || *ctrl_c_rx.borrow() {
            break;
        }
        if !rebind_requested.load(Ordering::SeqCst) {
            break;
        }

        let target_host = rebind_rx.borrow_and_update().clone();
        match bind_with_retry(&target_host, bound_port).await {
            Ok(new_listener) => {
                current_host = target_host;
                current_listener = Some(new_listener);
                {
                    let mut net = state.network.lock().unwrap();
                    net.listening_host = current_host.clone();
                    net.desired_host = current_host.clone();
                    net.switching = false;
                    net.last_error = None;
                }
                print_rebind_banner(&current_host, bound_port);
            }
            Err(e) => {
                let err_msg = format!(
                    "Failed to switch listen host to {}:{}: {}",
                    target_host, bound_port, e
                );
                eprintln!("{}", err_msg);
                let prev_lan_share = is_lan_accessible(&current_host);
                {
                    let db = state.db.lock().unwrap();
                    if let Ok(mut s) = db.get_settings() {
                        s.lan_share = prev_lan_share;
                        let _ = db.update_settings(&s);
                    }
                }
                state.rebind_tx.send_replace(current_host.clone());
                let _ = rebind_rx.borrow_and_update();
                {
                    let mut net = state.network.lock().unwrap();
                    net.desired_host = current_host.clone();
                    net.switching = false;
                    net.last_error = Some(err_msg);
                }
                current_listener = Some(bind_with_retry(&current_host, bound_port).await?);
            }
        }
    }

    Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_web_assets_include_split_js_and_css_modules() {
        let required = [
            "index.html",
            "style.css",
            "app.js",
            "i18n.js",
            "js/state.js",
            "js/utils.js",
            "js/url_state.js",
            "js/actions.js",
            "js/sidebar.js",
            "js/content.js",
            "js/inspector.js",
            "js/settings.js",
            "js/check.js",
            "js/scan.js",
            "js/player.js",
            "js/resizer.js",
            "js/mobile.js",
            "css/base.css",
            "css/sidebar.css",
            "css/content.css",
            "css/inspector.css",
            "css/modals.css",
            "css/settings.css",
            "css/mobile.css",
        ];
        for path in required {
            assert!(WebAssets::get(path).is_some(), "Missing embedded asset: {}", path);
            let resp = serve_embedded(path);
            assert_eq!(resp.status(), StatusCode::OK, "Asset failed to serve: {}", path);
        }
    }
}
