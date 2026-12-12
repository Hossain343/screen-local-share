use sls_protocol::DiscoveryBeacon;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;
use tokio::sync::watch;
use tracing::{debug, info, warn};

/// Scores an IPv4 interface so real Wi-Fi/Ethernet LAN adapters rank ahead of
/// VPN tunnels (e.g., `10.x.x.x`, `tun`, `wg`, `utun`) and virtual adapters.
fn interface_priority(name: &str, ip: Ipv4Addr) -> i32 {
    let lower = name.to_ascii_lowercase();
    let mut score = 0;

    let oct = ip.octets();
    if oct[0] == 192 && oct[1] == 168 {
        score += 100; // Classic home/office Wi-Fi / LAN router subnet
    } else if oct[0] == 172 && (16..=31).contains(&oct[1]) {
        score += 60;
    } else if oct[0] == 10 {
        score += 20; // Often VPN or corporate subnet
    } else if oct[0] == 169 && oct[1] == 254 {
        score -= 100; // Link-local APIPA
    }

    for vpn_kw in [
        "tun",
        "tap",
        "wg",
        "wireguard",
        "vpn",
        "utun",
        "tailscale",
        "zerotier",
        "wsl",
        "docker",
        "vethernet",
        "hyper-v",
        "vbox",
        "vmware",
        "virtual",
        "nordlynx",
        "sing-box",
        "nekobox",
        "clash",
        "v2ray",
    ] {
        if lower.contains(vpn_kw) {
            score -= 80;
        }
    }

    for lan_kw in ["wi-fi", "wifi", "wlan", "ethernet", "en0", "eth0"] {
        if lower.contains(lan_kw) {
            score += 40;
        }
    }

    score
}

/// Returns all non-loopback local IPv4 addresses sorted by LAN priority
/// (real Wi-Fi/Ethernet LAN IPs first, VPN/virtual IPs last).
pub fn list_local_lan_ips() -> Vec<String> {
    let mut candidates: Vec<(i32, Ipv4Addr)> = Vec::new();
    if let Ok(ifaces) = if_addrs::get_if_addrs() {
        for iface in ifaces {
            if iface.is_loopback() {
                continue;
            }
            if let IpAddr::V4(v4) = iface.ip() {
                if !v4.is_loopback() && !v4.is_link_local() && !v4.is_unspecified() {
                    let score = interface_priority(&iface.name, v4);
                    if !candidates.iter().any(|(_, ip)| *ip == v4) {
                        candidates.push((score, v4));
                    }
                }
            }
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    candidates
        .into_iter()
        .map(|(_, ip)| ip.to_string())
        .collect()
}

/// Detects the machine's best local LAN IPv4 address (preferring Wi-Fi/Ethernet
/// over VPN tunnels).
pub fn detect_local_lan_ip() -> String {
    if let Some(first) = list_local_lan_ips().into_iter().next() {
        return first;
    }
    if let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("8.8.8.8:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                return addr.ip().to_string();
            }
        }
    }
    "127.0.0.1".to_string()
}

/// A Sender discovered on the local network via UDP broadcast.
#[derive(Debug, Clone)]
pub struct DiscoveredHost {
    pub ip: IpAddr,
    pub control_port: u16,
    pub video_port: u16,
    pub host_name: String,
    pub window_title: String,
    pub requires_code: bool,
    pub last_seen: Instant,
}

/// Periodically broadcasts a `DiscoveryBeacon` on ALL local IPv4 interfaces
/// (both `255.255.255.255` and each interface's `/24` subnet broadcast) so
/// active VPNs on Windows never prevent LAN discovery on Wi-Fi/Ethernet.
pub async fn run_discovery_announcer(
    beacon: DiscoveryBeacon,
    discovery_port: u16,
    mut shutdown: watch::Receiver<bool>,
) {
    let Ok(payload) = beacon.encode() else {
        warn!("Could not encode discovery beacon");
        return;
    };

    let mut sockets: Vec<(UdpSocket, Vec<SocketAddr>)> = Vec::new();
    for ip_str in list_local_lan_ips() {
        if let Ok(IpAddr::V4(v4)) = ip_str.parse::<IpAddr>() {
            let bind_addr = SocketAddr::new(IpAddr::V4(v4), 0);
            if let Ok(sock) = UdpSocket::bind(bind_addr).await {
                if sock.set_broadcast(true).is_ok() {
                    let oct = v4.octets();
                    let subnet_bcast =
                        SocketAddr::from(([oct[0], oct[1], oct[2], 255], discovery_port));
                    let limited_bcast = SocketAddr::from(([255, 255, 255, 255], discovery_port));
                    let mut targets = vec![subnet_bcast];
                    if limited_bcast != subnet_bcast {
                        targets.push(limited_bcast);
                    }
                    sockets.push((sock, targets));
                }
            }
        }
    }

    // Fallback to wildcard socket if interface enumeration returned nothing
    if sockets.is_empty() {
        if let Ok(sock) = UdpSocket::bind("0.0.0.0:0").await {
            if sock.set_broadcast(true).is_ok() {
                sockets.push((
                    sock,
                    vec![SocketAddr::from(([255, 255, 255, 255], discovery_port))],
                ));
            }
        }
    }

    if sockets.is_empty() {
        warn!("Failed to bind any UDP socket for discovery announcer");
        return;
    }

    let mut interval = tokio::time::interval(Duration::from_millis(900));

    loop {
        tokio::select! {
            _ = interval.tick() => {
                for (sock, targets) in &sockets {
                    for dest in targets {
                        if let Err(e) = sock.send_to(&payload, dest).await {
                            warn!(error = %e, %dest, "Discovery broadcast send error");
                        }
                    }
                }
            }
            _ = shutdown.changed() => {
                if *shutdown.borrow() {
                    break;
                }
            }
        }
    }
}

/// Listens for `DiscoveryBeacon` broadcasts on `discovery_port` and updates `hosts`.
pub async fn run_discovery_listener(
    discovery_port: u16,
    hosts: Arc<RwLock<HashMap<IpAddr, DiscoveredHost>>>,
    mut shutdown: watch::Receiver<bool>,
) {
    let bind_addr = format!("0.0.0.0:{discovery_port}");
    let socket = match UdpSocket::bind(&bind_addr).await {
        Ok(socket) => socket,
        Err(e) => {
            warn!(error = %e, %bind_addr, "Failed to bind UDP discovery listener");
            return;
        }
    };
    info!(%bind_addr, "UDP discovery listener started");
    let mut buf = vec![0u8; 2048];
    let mut prune_tick = tokio::time::interval(Duration::from_secs(2));

    loop {
        tokio::select! {
            res = socket.recv_from(&mut buf) => {
                if let Ok((len, src)) = res {
                    if let Ok(beacon) = DiscoveryBeacon::decode(&buf[..len]) {
                        debug!(%src, host = %beacon.host_name, "Discovery beacon received");
                        let entry = DiscoveredHost {
                            ip: src.ip(),
                            control_port: beacon.control_port,
                            video_port: beacon.video_port,
                            host_name: beacon.host_name,
                            window_title: beacon.window_title,
                            requires_code: beacon.requires_code,
                            last_seen: Instant::now(),
                        };
                        if let Ok(mut map) = hosts.write() {
                            map.insert(src.ip(), entry);
                        }
                    }
                }
            }
            _ = prune_tick.tick() => {
                if let Ok(mut map) = hosts.write() {
                    let cutoff = Duration::from_secs(6);
                    map.retain(|_, h| h.last_seen.elapsed() < cutoff);
                }
            }
            _ = shutdown.changed() => {
                if *shutdown.borrow() {
                    break;
                }
            }
        }
    }
}
