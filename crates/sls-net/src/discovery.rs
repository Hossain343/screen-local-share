use sls_protocol::DiscoveryBeacon;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;
use tokio::sync::watch;
use tracing::{debug, warn};

/// Detects the machine's primary local LAN IPv4 address without sending any packets.
pub fn detect_local_lan_ip() -> String {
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

/// Periodically broadcasts a `DiscoveryBeacon` on the LAN until `shutdown` triggers.
///
/// Binds to the detected local LAN IP (when IPv4) so Windows with multiple
/// virtual adapters (WSL, Docker, VPN) still broadcasts on the real Wi-Fi/Ethernet
/// interface, and sends to both `255.255.255.255` and the `/24` subnet broadcast.
pub async fn run_discovery_announcer(
    beacon: DiscoveryBeacon,
    discovery_port: u16,
    mut shutdown: watch::Receiver<bool>,
) {
    let local_ip_str = detect_local_lan_ip();
    let bind_addr = if local_ip_str != "127.0.0.1" {
        format!("{local_ip_str}:0")
    } else {
        "0.0.0.0:0".to_string()
    };

    let socket = match UdpSocket::bind(&bind_addr).await {
        Ok(s) => s,
        Err(_) => match UdpSocket::bind("0.0.0.0:0").await {
            Ok(s) => s,
            Err(_) => {
                warn!("Failed to bind UDP socket for discovery announcer");
                return;
            }
        },
    };
    if let Err(e) = socket.set_broadcast(true) {
        warn!(error = %e, "Failed to enable UDP broadcast on announcer socket");
        return;
    }
    let Ok(payload) = beacon.encode() else {
        return;
    };

    let mut targets = vec![SocketAddr::from(([255, 255, 255, 255], discovery_port))];
    if let Ok(IpAddr::V4(v4)) = local_ip_str.parse::<IpAddr>() {
        let oct = v4.octets();
        let subnet_bcast = SocketAddr::from(([oct[0], oct[1], oct[2], 255], discovery_port));
        if subnet_bcast != targets[0] {
            targets.push(subnet_bcast);
        }
    }

    let mut interval = tokio::time::interval(Duration::from_millis(900));

    loop {
        tokio::select! {
            _ = interval.tick() => {
                for dest in &targets {
                    if let Err(e) = socket.send_to(&payload, dest).await {
                        debug!(error = %e, %dest, "Discovery broadcast send error");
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
    let Ok(socket) = UdpSocket::bind(&bind_addr).await else {
        warn!(%bind_addr, "Failed to bind UDP discovery listener");
        return;
    };
    let mut buf = vec![0u8; 2048];
    let mut prune_tick = tokio::time::interval(Duration::from_secs(2));

    loop {
        tokio::select! {
            res = socket.recv_from(&mut buf) => {
                if let Ok((len, src)) = res {
                    if let Ok(beacon) = DiscoveryBeacon::decode(&buf[..len]) {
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
