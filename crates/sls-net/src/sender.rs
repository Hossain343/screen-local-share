use crate::discovery::run_discovery_announcer;
use sls_capture::{capture_frame, encode_jpeg, inject_input, CaptureTarget};
use sls_protocol::{
    fragment_video_frame, generate_4_digit_code, AppSettings, ControlMessage, DiscoveryBeacon,
    PairingPolicy, PROTOCOL_VERSION,
};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::watch;
use tracing::{debug, error, info, warn};

/// Info about a currently connected Receiver client.
#[derive(Debug, Clone)]
pub struct ConnectedClient {
    pub id: u64,
    pub name: String,
    pub tcp_addr: SocketAddr,
    pub video_udp_addr: SocketAddr,
}

/// Live Sender telemetry snapshot for the UI.
#[derive(Debug, Clone)]
pub struct SenderSnapshot {
    pub running: bool,
    pub pairing_code: String,
    pub target_title: String,
    pub control_port: u16,
    pub video_port: u16,
    pub clients: Vec<ConnectedClient>,
    pub current_fps: f32,
    pub bitrate_kbps: u32,
    pub last_error: Option<String>,
}

/// Handle to a running multi-client Sender session.
pub struct SenderHandle {
    shutdown_tx: watch::Sender<bool>,
    snapshot: Arc<RwLock<SenderSnapshot>>,
}

impl SenderHandle {
    /// Starts a new Sender session on the provided Tokio runtime.
    pub fn start(
        rt: &tokio::runtime::Handle,
        target: CaptureTarget,
        settings: AppSettings,
    ) -> Self {
        let pairing_code = generate_4_digit_code();
        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        let snapshot = Arc::new(RwLock::new(SenderSnapshot {
            running: true,
            pairing_code: pairing_code.clone(),
            target_title: target.title.clone(),
            control_port: settings.control_port,
            video_port: settings.video_port,
            clients: Vec::new(),
            current_fps: 0.0,
            bitrate_kbps: 0,
            last_error: None,
        }));

        let clients: Arc<RwLock<HashMap<u64, ConnectedClient>>> =
            Arc::new(RwLock::new(HashMap::new()));
        let next_client_id = Arc::new(AtomicU64::new(1));

        // 1. Optional UDP broadcast discovery announcer
        if settings.enable_discovery {
            let host_name = std::env::var("COMPUTERNAME")
                .or_else(|_| std::env::var("HOSTNAME"))
                .unwrap_or_else(|_| "LAN-Sender".to_string());
            let beacon = DiscoveryBeacon::new(
                host_name,
                target.title.clone(),
                settings.control_port,
                settings.video_port,
                settings.pairing_policy == PairingPolicy::Require4DigitCode,
            );
            let rx = shutdown_rx.clone();
            rt.spawn(run_discovery_announcer(beacon, settings.discovery_port, rx));
        }

        // 2. TCP control + handshake + remote input listener (multi-client)
        {
            let clients = Arc::clone(&clients);
            let snapshot = Arc::clone(&snapshot);
            let next_client_id = Arc::clone(&next_client_id);
            let target = target.clone();
            let settings = settings.clone();
            let pairing_code = pairing_code.clone();
            let mut rx = shutdown_rx.clone();

            rt.spawn(async move {
                let bind_addr = format!("0.0.0.0:{}", settings.control_port);
                let listener = match TcpListener::bind(&bind_addr).await {
                    Ok(l) => l,
                    Err(e) => {
                        error!(error = %e, %bind_addr, "Sender TCP bind failed");
                        if let Ok(mut snap) = snapshot.write() {
                            snap.running = false;
                            snap.last_error = Some(format!("TCP bind {bind_addr} failed: {e}"));
                        }
                        return;
                    }
                };
                info!(%bind_addr, "Sender TCP control server listening");

                loop {
                    tokio::select! {
                        accept_res = listener.accept() => {
                            match accept_res {
                                Ok((stream, peer_addr)) => {
                                    info!(%peer_addr, "TCP client connected");
                                    let _ = stream.set_nodelay(true);
                                    let clients = Arc::clone(&clients);
                                    let snapshot = Arc::clone(&snapshot);
                                    let target = target.clone();
                                    let settings = settings.clone();
                                    let pairing_code = pairing_code.clone();
                                    let client_id = next_client_id.fetch_add(1, Ordering::Relaxed);
                                    let client_rx = rx.clone();

                                    tokio::spawn(async move {
                                        handle_client_connection(
                                            stream,
                                            peer_addr,
                                            client_id,
                                            pairing_code,
                                            target,
                                            settings,
                                            clients,
                                            snapshot,
                                            client_rx,
                                        )
                                        .await;
                                    });
                                }
                                Err(e) => {
                                    warn!(error = %e, "TCP accept error");
                                }
                            }
                        }
                        _ = rx.changed() => {
                            if *rx.borrow() {
                                break;
                            }
                        }
                    }
                }
            });
        }

        // 3. Single capture + encode + multi-client UDP video fan-out loop
        {
            let clients = Arc::clone(&clients);
            let snapshot = Arc::clone(&snapshot);
            let mut rx = shutdown_rx;

            rt.spawn(async move {
                let udp_socket = match UdpSocket::bind("0.0.0.0:0").await {
                    Ok(s) => s,
                    Err(e) => {
                        error!(error = %e, "Sender UDP video socket bind failed");
                        if let Ok(mut snap) = snapshot.write() {
                            snap.last_error = Some(format!("UDP video socket failed: {e}"));
                        }
                        return;
                    }
                };
                info!(local_addr = ?udp_socket.local_addr(), "Sender UDP video socket ready");

                let frame_counter = AtomicU32::new(1);
                let fps = settings.target_fps.clamp(5, 120);
                let frame_interval = Duration::from_secs_f64(1.0 / fps as f64);
                let start_instant = Instant::now();
                let mut stats_window_start = Instant::now();
                let mut frames_in_window = 0u32;
                let mut bytes_in_window = 0usize;

                loop {
                    let tick_start = Instant::now();
                    if *rx.borrow() {
                        break;
                    }

                    // Snapshot current client UDP destinations without holding the lock across awaits.
                    let destinations: Vec<SocketAddr> = clients
                        .read()
                        .map(|m| m.values().map(|c| c.video_udp_addr).collect())
                        .unwrap_or_default();

                    if !destinations.is_empty() {
                        let cap_target = target.clone();
                        let quality = settings.jpeg_quality;
                        let encoded = tokio::task::spawn_blocking(move || {
                            let frame = capture_frame(&cap_target)?;
                            let jpeg = encode_jpeg(&frame, quality)?;
                            Ok::<_, sls_capture::CaptureError>((frame.width, frame.height, jpeg))
                        })
                        .await;

                        match &encoded {
                            Ok(Err(e)) => error!(error = %e, "Screen capture or JPEG encoding failed"),
                            Err(e) => error!(error = %e, "Screen capture worker task failed"),
                            Ok(Ok(_)) => {}
                        }

                        if let Ok(Ok((w, h, jpeg))) = encoded {
                            let frame_id = frame_counter.fetch_add(1, Ordering::Relaxed);
                            let ts_ms = start_instant.elapsed().as_millis() as u32;
                            let packets = fragment_video_frame(frame_id, w, h, ts_ms, &jpeg);

                            for dest in &destinations {
                                for pkt in &packets {
                                    if let Err(e) = udp_socket.send_to(pkt, dest).await {
                                        error!(error = %e, destination = %dest, "Video UDP send failed");
                                    }
                                }
                            }

                            frames_in_window += 1;
                            bytes_in_window += jpeg.len();
                        }
                    }

                    let elapsed = stats_window_start.elapsed();
                    if elapsed >= Duration::from_secs(1) {
                        let secs = elapsed.as_secs_f32().max(0.001);
                        let measured_fps = frames_in_window as f32 / secs;
                        let kbps = ((bytes_in_window as f32 * 8.0) / 1000.0 / secs) as u32;
                        if let Ok(mut snap) = snapshot.write() {
                            snap.current_fps = measured_fps;
                            snap.bitrate_kbps = kbps;
                        }
                        frames_in_window = 0;
                        bytes_in_window = 0;
                        stats_window_start = Instant::now();
                    }

                    let spent = tick_start.elapsed();
                    if spent < frame_interval {
                        tokio::select! {
                            _ = tokio::time::sleep(frame_interval - spent) => {}
                            _ = rx.changed() => {
                                if *rx.borrow() {
                                    break;
                                }
                            }
                        }
                    }
                }

                if let Ok(mut snap) = snapshot.write() {
                    snap.running = false;
                    snap.clients.clear();
                }
            });
        }

        Self {
            shutdown_tx,
            snapshot,
        }
    }

    pub fn snapshot(&self) -> SenderSnapshot {
        self.snapshot
            .read()
            .map(|s| s.clone())
            .unwrap_or_else(|_| SenderSnapshot {
                running: false,
                pairing_code: String::new(),
                target_title: String::new(),
                control_port: 0,
                video_port: 0,
                clients: Vec::new(),
                current_fps: 0.0,
                bitrate_kbps: 0,
                last_error: Some("State lock poisoned".to_string()),
            })
    }

    pub fn stop(&self) {
        let _ = self.shutdown_tx.send(true);
    }
}

impl Drop for SenderHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

#[allow(clippy::too_many_arguments)]
async fn handle_client_connection(
    mut stream: TcpStream,
    peer_addr: SocketAddr,
    client_id: u64,
    pairing_code: String,
    target: CaptureTarget,
    settings: AppSettings,
    clients: Arc<RwLock<HashMap<u64, ConnectedClient>>>,
    snapshot: Arc<RwLock<SenderSnapshot>>,
    mut shutdown: watch::Receiver<bool>,
) {
    // Read initial HandshakeRequest with timeout
    let handshake = tokio::time::timeout(
        Duration::from_millis(settings.connect_timeout_ms.max(1000)),
        read_control_message(&mut stream),
    )
    .await;

    let Ok(Ok(ControlMessage::HandshakeRequest {
        protocol_version,
        client_name,
        pairing_code: provided_code,
        client_video_udp_port,
    })) = handshake
    else {
        debug!(%peer_addr, "Client failed to send valid HandshakeRequest");
        return;
    };

    let host_name = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "LAN-Sender".to_string());

    // Validate protocol version, pairing policy, and max_clients
    let mut reject_reason = None;
    if protocol_version != PROTOCOL_VERSION {
        reject_reason = Some(format!(
            "Protocol version mismatch (server v{PROTOCOL_VERSION}, client v{protocol_version})"
        ));
    } else if settings.pairing_policy == PairingPolicy::Require4DigitCode
        && provided_code.trim() != pairing_code
    {
        reject_reason = Some("Invalid 4-digit pairing code".to_string());
    } else if let Ok(map) = clients.read() {
        if map.len() >= settings.max_clients {
            reject_reason = Some(format!(
                "Maximum simultaneous clients ({}) reached",
                settings.max_clients
            ));
        }
    }

    if let Some(reason) = reject_reason {
        let resp = ControlMessage::HandshakeResponse {
            accepted: false,
            client_id: 0,
            reason: Some(reason),
            host_name,
            window_title: target.title.clone(),
            video_port: settings.video_port,
        };
        let _ = write_control_message(&mut stream, &resp).await;
        return;
    }

    let video_udp_addr = SocketAddr::new(peer_addr.ip(), client_video_udp_port);
    let client_info = ConnectedClient {
        id: client_id,
        name: if client_name.trim().is_empty() {
            format!("Client-{client_id}")
        } else {
            client_name
        },
        tcp_addr: peer_addr,
        video_udp_addr,
    };

    if let Ok(mut map) = clients.write() {
        map.insert(client_id, client_info.clone());
        if let Ok(mut snap) = snapshot.write() {
            snap.clients = map.values().cloned().collect();
        }
    }

    let accept_resp = ControlMessage::HandshakeResponse {
        accepted: true,
        client_id,
        reason: None,
        host_name,
        window_title: target.title.clone(),
        video_port: settings.video_port,
    };
    if write_control_message(&mut stream, &accept_resp)
        .await
        .is_err()
    {
        remove_client(client_id, &clients, &snapshot);
        return;
    }

    info!(client_id, %peer_addr, %video_udp_addr, "Receiver client connected; handshake accepted");

    // Process incoming remote input events & heartbeats concurrently
    loop {
        tokio::select! {
            msg_res = read_control_message(&mut stream) => {
                match msg_res {
                    Ok(ControlMessage::Input(mut ev)) => {
                        ev.clamp_coords();
                        let t = target.clone();
                        let _ = tokio::task::spawn_blocking(move || {
                            let _ = inject_input(&t, &ev);
                        }).await;
                    }
                    Ok(ControlMessage::Heartbeat { timestamp_ms }) => {
                        let _ = write_control_message(&mut stream, &ControlMessage::Heartbeat { timestamp_ms }).await;
                    }
                    Ok(ControlMessage::Disconnect { .. }) | Err(_) => {
                        break;
                    }
                    _ => {}
                }
            }
            _ = shutdown.changed() => {
                if *shutdown.borrow() {
                    let _ = write_control_message(&mut stream, &ControlMessage::Disconnect {
                        reason: "Sender stopped session".to_string(),
                    }).await;
                    break;
                }
            }
        }
    }

    remove_client(client_id, &clients, &snapshot);
    info!(client_id, %peer_addr, "Receiver client disconnected");
}

fn remove_client(
    client_id: u64,
    clients: &Arc<RwLock<HashMap<u64, ConnectedClient>>>,
    snapshot: &Arc<RwLock<SenderSnapshot>>,
) {
    if let Ok(mut map) = clients.write() {
        map.remove(&client_id);
        if let Ok(mut snap) = snapshot.write() {
            snap.clients = map.values().cloned().collect();
        }
    }
}

pub(crate) async fn read_control_message(stream: &mut TcpStream) -> Result<ControlMessage, String> {
    let mut len_buf = [0u8; 4];
    stream
        .read_exact(&mut len_buf)
        .await
        .map_err(|e| e.to_string())?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len > sls_protocol::packet::MAX_CONTROL_MESSAGE_BYTES {
        return Err("Control message too large".to_string());
    }
    let mut payload = vec![0u8; len];
    stream
        .read_exact(&mut payload)
        .await
        .map_err(|e| e.to_string())?;
    ControlMessage::decode_payload(&payload).map_err(|e| e.to_string())
}

pub(crate) async fn write_control_message(
    stream: &mut TcpStream,
    msg: &ControlMessage,
) -> Result<(), String> {
    let bytes = msg.encode().map_err(|e| e.to_string())?;
    stream.write_all(&bytes).await.map_err(|e| e.to_string())
}
