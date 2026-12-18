use crate::config::AppPaths;
use crate::db::{AppSettings, BatchOp, Database, FileFilter, FixOptions};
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
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::sync::{Semaphore, watch};
use tokio_util::io::ReaderStream;

const HOST_LOCAL: &str = "127.0.0.1";
const HOST_LAN: &str = "0.0.0.0";

#[derive(Embed)]
#[folder = "web/"]
struct WebAssets;

struct NetworkRuntime {
    listening_host: String,
    desired_host: String,
    port: u16,
    host_override: Option<String>,
    switching: bool,
    last_error: Option<String>,
}

#[derive(Serialize)]
struct NetworkStatus {
    lan_share: bool,
    lan_accessible: bool,
    listening_host: String,
    port: u16,
    host_override: Option<String>,
    local_url: String,
    lan_urls: Vec<String>,
    switching: bool,
    last_error: Option<String>,
}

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
    (status, Json(ApiErrorBody { error: msg.to_string() })).into_response()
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
        .route("/api/check", get(api_check_library))
        .route("/api/check/fix", post(api_fix_library))
        .route("/api/batch", post(api_apply_batch))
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

        let server_fut = axum::serve(listener, app.clone()).with_graceful_shutdown(async move {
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
                let err_msg = format!("Failed to switch listen host to {}:{}: {}", target_host, bound_port, e);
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

async fn bind_initial_listener(
    host: &str,
    port: Option<u16>,
) -> Result<(tokio::net::TcpListener, u16)> {
    match port {
        Some(p) => {
            let l = tokio::net::TcpListener::bind((host, p))
                .await
                .map_err(|e| {
                    anyhow::anyhow!(
                        "Failed to bind {}:{} (port may already be in use): {}",
                        host,
                        p,
                        e
                    )
                })?;
            Ok((l, p))
        }
        None => {
            for p in 18470u16..18500u16 {
                if let Ok(l) = tokio::net::TcpListener::bind((host, p)).await {
                    return Ok((l, p));
                }
            }
            let l = tokio::net::TcpListener::bind((host, 0)).await?;
            let p = l.local_addr()?.port();
            Ok((l, p))
        }
    }
}

async fn bind_with_retry(host: &str, port: u16) -> Result<tokio::net::TcpListener> {
    let mut last_err = None;
    for delay_ms in [0u64, 30, 80, 150, 300, 500] {
        if delay_ms > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
        }
        match tokio::net::TcpListener::bind((host, port)).await {
            Ok(l) => return Ok(l),
            Err(e) => last_err = Some(e),
        }
    }
    Err(anyhow::anyhow!(
        "Failed to bind {}:{} (port may already be in use): {}",
        host,
        port,
        last_err.unwrap()
    ))
}

fn is_wildcard_host(host: &str) -> bool {
    matches!(host, "0.0.0.0" | "::" | "[::]")
}

fn is_loopback_host(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") || host == "::1" || host == "[::1]" {
        return true;
    }
    host.parse::<std::net::IpAddr>()
        .map(|ip| ip.is_loopback())
        .unwrap_or(false)
}

fn is_lan_accessible(host: &str) -> bool {
    is_wildcard_host(host) || !is_loopback_host(host)
}

fn format_http_url(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("http://[{}]:{}", host, port)
    } else {
        format!("http://{}:{}", host, port)
    }
}

fn format_local_url(host: &str, port: u16) -> String {
    if is_wildcard_host(host) {
        format!("http://{}:{}", HOST_LOCAL, port)
    } else {
        format_http_url(host, port)
    }
}

fn build_lan_urls(listening_host: &str, port: u16) -> Vec<String> {
    if is_wildcard_host(listening_host) {
        detect_lan_ipv4_addrs()
            .into_iter()
            .map(|ip| format!("http://{}:{}", ip, port))
            .collect()
    } else if !is_loopback_host(listening_host) {
        vec![format_http_url(listening_host, port)]
    } else {
        Vec::new()
    }
}

fn print_listen_banner(host: &str, port: u16) {
    let local_url = format_local_url(host, port);
    if is_wildcard_host(host) {
        println!(
            "mtag server listening on {} (bound to {}:{})",
            local_url, host, port
        );
        for url in build_lan_urls(host, port) {
            println!("  LAN: {}", url);
        }
    } else {
        println!("mtag server listening on {}", local_url);
    }
}

fn print_rebind_banner(host: &str, port: u16) {
    let local_url = format_local_url(host, port);
    if is_wildcard_host(host) {
        println!(
            "LAN sharing enabled — now listening on {} (bound to {}:{})",
            local_url, host, port
        );
        for url in build_lan_urls(host, port) {
            println!("  LAN: {}", url);
        }
    } else {
        println!("LAN sharing disabled — now listening on {}", local_url);
    }
}

fn is_rfc1918(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    a == 10 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168)
}

fn is_benchmark_or_fake_ip(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    a == 198 && (b == 18 || b == 19)
}

fn is_usable_lan_ipv4(ip: Ipv4Addr) -> bool {
    !ip.is_loopback()
        && !ip.is_unspecified()
        && !ip.is_link_local()
        && !ip.is_multicast()
        && !ip.is_broadcast()
        && !is_benchmark_or_fake_ip(ip)
}

fn udp_probe_ipv4(target: &str) -> Option<Ipv4Addr> {
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect(target).ok()?;
    match sock.local_addr().ok()? {
        std::net::SocketAddr::V4(v4) => {
            let ip = *v4.ip();
            if is_usable_lan_ipv4(ip) {
                Some(ip)
            } else {
                None
            }
        }
        std::net::SocketAddr::V6(_) => None,
    }
}

#[cfg(windows)]
fn detect_lan_ipv4_addrs() -> Vec<Ipv4Addr> {
    use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, NO_ERROR};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
        GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows_sys::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};

    const IF_OPER_STATUS_UP: i32 = 1;
    const IF_TYPE_ETHERNET_CSMACD: u32 = 6;
    const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;
    const IF_TYPE_IEEE80211: u32 = 71;

    let primary_ip = udp_probe_ipv4("1.1.1.1:80");
    let mut scored: Vec<(u8, Ipv4Addr)> = Vec::new();

    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut buf_len: u32 = 16 * 1024;
    let mut buf: Vec<u8> = vec![0u8; buf_len as usize];

    let mut status = unsafe {
        GetAdaptersAddresses(
            AF_INET as u32,
            flags,
            std::ptr::null(),
            buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH,
            &mut buf_len,
        )
    };
    if status == ERROR_BUFFER_OVERFLOW {
        buf.resize(buf_len as usize, 0);
        status = unsafe {
            GetAdaptersAddresses(
                AF_INET as u32,
                flags,
                std::ptr::null(),
                buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH,
                &mut buf_len,
            )
        };
    }

    if status == NO_ERROR {
        let mut ptr = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !ptr.is_null() {
            let adapter = unsafe { &*ptr };
            if adapter.OperStatus == IF_OPER_STATUS_UP
                && adapter.IfType != IF_TYPE_SOFTWARE_LOOPBACK
            {
                let is_phys_lan = matches!(
                    adapter.IfType,
                    IF_TYPE_ETHERNET_CSMACD | IF_TYPE_IEEE80211
                );
                let mut uptr = adapter.FirstUnicastAddress;
                while !uptr.is_null() {
                    let unicast = unsafe { &*uptr };
                    let sa = unicast.Address.lpSockaddr;
                    if !sa.is_null() {
                        let family = unsafe { (*sa).sa_family };
                        if family == AF_INET {
                            let sin = unsafe { &*(sa as *const SOCKADDR_IN) };
                            let bytes = unsafe { sin.sin_addr.S_un.S_addr.to_ne_bytes() };
                            let ip = Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3]);
                            if is_usable_lan_ipv4(ip) {
                                let prio = if Some(ip) == primary_ip && is_rfc1918(ip) {
                                    0
                                } else if is_phys_lan && is_rfc1918(ip) {
                                    1
                                } else if Some(ip) == primary_ip {
                                    2
                                } else if is_rfc1918(ip) {
                                    3
                                } else if is_phys_lan {
                                    4
                                } else {
                                    5
                                };
                                scored.push((prio, ip));
                            }
                        }
                    }
                    uptr = unicast.Next;
                }
            }
            ptr = adapter.Next;
        }
    }

    if let Some(ip) = primary_ip {
        let prio = if is_rfc1918(ip) { 0 } else { 2 };
        scored.push((prio, ip));
    }

    scored.sort_by_key(|(prio, ip)| (*prio, ip.octets()));
    let mut out = Vec::new();
    for (_, ip) in scored {
        if !out.contains(&ip) {
            out.push(ip);
        }
    }
    out
}

#[cfg(not(windows))]
fn detect_lan_ipv4_addrs() -> Vec<Ipv4Addr> {
    let mut out = Vec::new();
    for target in ["1.1.1.1:80", "192.168.0.1:80", "10.0.0.1:80", "172.16.0.1:80"] {
        if let Some(ip) = udp_probe_ipv4(target) {
            if !out.contains(&ip) {
                out.push(ip);
            }
        }
    }
    out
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

async fn api_get_network(State(state): State<AppState>) -> Response {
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

#[derive(Deserialize)]
struct FixRequest {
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

async fn api_fix_library(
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

async fn api_apply_batch(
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_classification_and_urls() {
        assert!(is_loopback_host("127.0.0.1"));
        assert!(is_loopback_host("localhost"));
        assert!(is_loopback_host("::1"));
        assert!(!is_lan_accessible("127.0.0.1"));
        assert!(is_lan_accessible("0.0.0.0"));
        assert!(is_lan_accessible("192.0.2.10"));
        assert_eq!(format_local_url("0.0.0.0", 18470), "http://127.0.0.1:18470");
        assert_eq!(format_local_url("127.0.0.1", 18470), "http://127.0.0.1:18470");
        assert_eq!(format_local_url("::1", 18470), "http://[::1]:18470");
        assert_eq!(
            build_lan_urls("192.0.2.10", 18470),
            vec!["http://192.0.2.10:18470".to_string()]
        );
        assert!(build_lan_urls("127.0.0.1", 18470).is_empty());
    }

    #[test]
    fn lan_ipv4_filtering() {
        assert!(is_usable_lan_ipv4(Ipv4Addr::new(192, 168, 1, 10)));
        assert!(is_usable_lan_ipv4(Ipv4Addr::new(10, 0, 0, 5)));
        assert!(is_usable_lan_ipv4(Ipv4Addr::new(172, 16, 0, 2)));
        assert!(!is_usable_lan_ipv4(Ipv4Addr::new(127, 0, 0, 1)));
        assert!(!is_usable_lan_ipv4(Ipv4Addr::new(169, 254, 1, 2)));
        assert!(!is_usable_lan_ipv4(Ipv4Addr::new(198, 18, 0, 1)));
        assert!(!is_usable_lan_ipv4(Ipv4Addr::new(0, 0, 0, 0)));
    }
}
