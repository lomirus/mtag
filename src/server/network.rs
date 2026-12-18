use anyhow::Result;
use serde::Serialize;
use std::net::Ipv4Addr;

pub(super) const HOST_LOCAL: &str = "127.0.0.1";
pub(super) const HOST_LAN: &str = "0.0.0.0";

pub(super) struct NetworkRuntime {
    pub(super) listening_host: String,
    pub(super) desired_host: String,
    pub(super) port: u16,
    pub(super) host_override: Option<String>,
    pub(super) switching: bool,
    pub(super) last_error: Option<String>,
}

#[derive(Serialize)]
pub(super) struct NetworkStatus {
    pub(super) lan_share: bool,
    pub(super) lan_accessible: bool,
    pub(super) listening_host: String,
    pub(super) port: u16,
    pub(super) host_override: Option<String>,
    pub(super) local_url: String,
    pub(super) lan_urls: Vec<String>,
    pub(super) switching: bool,
    pub(super) last_error: Option<String>,
}

pub(super) async fn bind_initial_listener(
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

pub(super) async fn bind_with_retry(host: &str, port: u16) -> Result<tokio::net::TcpListener> {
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

pub(super) fn is_wildcard_host(host: &str) -> bool {
    matches!(host, "0.0.0.0" | "::" | "[::]")
}

pub(super) fn is_loopback_host(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") || host == "::1" || host == "[::1]" {
        return true;
    }
    host.parse::<std::net::IpAddr>()
        .map(|ip| ip.is_loopback())
        .unwrap_or(false)
}

pub(super) fn is_lan_accessible(host: &str) -> bool {
    is_wildcard_host(host) || !is_loopback_host(host)
}

pub(super) fn format_http_url(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("http://[{}]:{}", host, port)
    } else {
        format!("http://{}:{}", host, port)
    }
}

pub(super) fn format_local_url(host: &str, port: u16) -> String {
    if is_wildcard_host(host) {
        format!("http://{}:{}", HOST_LOCAL, port)
    } else {
        format_http_url(host, port)
    }
}

pub(super) fn build_lan_urls(listening_host: &str, port: u16) -> Vec<String> {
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

pub(super) fn print_listen_banner(host: &str, port: u16) {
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

pub(super) fn print_rebind_banner(host: &str, port: u16) {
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

#[cfg(windows)]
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
        assert_eq!(
            format_local_url("127.0.0.1", 18470),
            "http://127.0.0.1:18470"
        );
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
