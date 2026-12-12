use crate::sender::{read_control_message, write_control_message};
use sls_protocol::{
    parse_video_chunk, ControlMessage, FrameAssembler, LastSession, RemoteInputEvent,
    PROTOCOL_VERSION,
};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::{mpsc, watch};
use tracing::{debug, error, info, warn};
use zune_jpeg::JpegDecoder;

/// Decoded RGB24 video frame ready for GPU texture upload.
#[derive(Debug, Clone)]
pub struct DecodedFrame {
    pub frame_id: u32,
    pub width: usize,
    pub height: usize,
    /// Tightly packed RGB24 pixels.
    pub rgb: Vec<u8>,
}

/// Explicit Receiver connection state machine so the UI can always show
/// transparent status and allow immediate cancellation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionState {
    Idle,
    AutoReconnecting {
        target: String,
        started_at: Instant,
    },
    Connecting {
        target: String,
    },
    Authenticating {
        target: String,
    },
    Connected {
        host_name: String,
        window_title: String,
        sender_ip: String,
        control_port: u16,
    },
    Failed {
        reason: String,
        was_auto_reconnect: bool,
    },
    Cancelled,
}

/// Live Receiver handle used by the UI.
pub struct ReceiverHandle {
    cancel_tx: watch::Sender<bool>,
    input_tx: mpsc::UnboundedSender<RemoteInputEvent>,
    state: Arc<RwLock<ConnectionState>>,
    latest_frame: Arc<RwLock<Option<DecodedFrame>>>,
    fps: Arc<RwLock<f32>>,
    last_successful_session: Arc<RwLock<Option<LastSession>>>,
}

impl ReceiverHandle {
    /// Initiates a connection (or cancelable auto-reconnect) to a Sender.
    #[allow(clippy::too_many_arguments)]
    pub fn connect(
        rt: &tokio::runtime::Handle,
        sender_ip: String,
        control_port: u16,
        pairing_code: String,
        client_name: String,
        connect_timeout_ms: u64,
        is_auto_reconnect: bool,
    ) -> Self {
        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        let (input_tx, mut input_rx) = mpsc::unbounded_channel::<RemoteInputEvent>();

        let target_label = format!("{sender_ip}:{control_port}");
        let initial_state = if is_auto_reconnect {
            ConnectionState::AutoReconnecting {
                target: target_label.clone(),
                started_at: Instant::now(),
            }
        } else {
            ConnectionState::Connecting {
                target: target_label.clone(),
            }
        };

        let state = Arc::new(RwLock::new(initial_state));
        let latest_frame: Arc<RwLock<Option<DecodedFrame>>> = Arc::new(RwLock::new(None));
        let fps = Arc::new(RwLock::new(0.0f32));
        let last_successful_session = Arc::new(RwLock::new(None));

        let state_bg = Arc::clone(&state);
        let frame_bg = Arc::clone(&latest_frame);
        let fps_bg = Arc::clone(&fps);
        let session_bg = Arc::clone(&last_successful_session);

        rt.spawn(async move {
            let timeout = Duration::from_millis(connect_timeout_ms.max(800));

            // 1. Bind local UDP video receiver socket first so we know our port
            let udp_socket = match UdpSocket::bind("0.0.0.0:0").await {
                Ok(s) => s,
                Err(e) => {
                    error!(error = %e, "Receiver UDP socket bind failed");
                    set_state(
                        &state_bg,
                        ConnectionState::Failed {
                            reason: format!("Could not bind local UDP socket: {e}"),
                            was_auto_reconnect: is_auto_reconnect,
                        },
                    );
                    return;
                }
            };
            let local_udp_port = match udp_socket.local_addr() {
                Ok(a) => a.port(),
                Err(e) => {
                    set_state(
                        &state_bg,
                        ConnectionState::Failed {
                            reason: format!("Local UDP port error: {e}"),
                            was_auto_reconnect: is_auto_reconnect,
                        },
                    );
                    return;
                }
            };

            // 2. TCP connect with timeout & immediate cancellation support
            let addr = format!("{sender_ip}:{control_port}");
            let tcp_connect = tokio::select! {
                res = tokio::time::timeout(timeout, TcpStream::connect(&addr)) => res,
                _ = cancel_rx.changed() => {
                    if *cancel_rx.borrow() {
                        set_state(&state_bg, ConnectionState::Cancelled);
                        return;
                    }
                    return;
                }
            };

            let mut stream = match tcp_connect {
                Ok(Ok(s)) => s,
                Ok(Err(e)) => {
                    error!(error = %e, %addr, "TCP connection failed");
                    set_state(
                        &state_bg,
                        ConnectionState::Failed {
                            reason: format!("Could not reach {addr}: {e}"),
                            was_auto_reconnect: is_auto_reconnect,
                        },
                    );
                    return;
                }
                Err(_) => {
                    warn!(%addr, timeout_ms = timeout.as_millis(), "TCP connection timed out");
                    set_state(
                        &state_bg,
                        ConnectionState::Failed {
                            reason: format!(
                                "Connection to {addr} timed out after {} ms",
                                timeout.as_millis()
                            ),
                            was_auto_reconnect: is_auto_reconnect,
                        },
                    );
                    return;
                }
            };
            info!(%addr, "TCP connection established");
            let _ = stream.set_nodelay(true);

            // 3. Handshake & 4-digit pairing code authentication
            set_state(
                &state_bg,
                ConnectionState::Authenticating {
                    target: target_label.clone(),
                },
            );

            let req = ControlMessage::HandshakeRequest {
                protocol_version: PROTOCOL_VERSION,
                client_name,
                pairing_code: pairing_code.clone(),
                client_video_udp_port: local_udp_port,
            };
            if let Err(e) = write_control_message(&mut stream, &req).await {
                error!(error = %e, %addr, "Sending handshake request failed");
                set_state(
                    &state_bg,
                    ConnectionState::Failed {
                        reason: format!("Handshake send failed: {e}"),
                        was_auto_reconnect: is_auto_reconnect,
                    },
                );
                return;
            }

            let resp_res = tokio::select! {
                r = tokio::time::timeout(timeout, read_control_message(&mut stream)) => r,
                _ = cancel_rx.changed() => {
                    if *cancel_rx.borrow() {
                        set_state(&state_bg, ConnectionState::Cancelled);
                        return;
                    }
                    return;
                }
            };

            let (host_name, window_title, video_port) = match resp_res {
                Ok(Ok(ControlMessage::HandshakeResponse {
                    accepted: true,
                    host_name,
                    window_title,
                    video_port,
                    ..
                })) => (host_name, window_title, video_port),
                Ok(Ok(ControlMessage::HandshakeResponse {
                    accepted: false,
                    reason,
                    ..
                })) => {
                    warn!(%addr, reason = ?reason, "Sender rejected handshake");
                    set_state(
                        &state_bg,
                        ConnectionState::Failed {
                            reason: reason.unwrap_or_else(|| "Handshake rejected".to_string()),
                            was_auto_reconnect: is_auto_reconnect,
                        },
                    );
                    return;
                }
                Ok(Err(e)) => {
                    error!(error = %e, %addr, "Reading handshake response failed");
                    set_state(
                        &state_bg,
                        ConnectionState::Failed {
                            reason: format!("Handshake error: {e}"),
                            was_auto_reconnect: is_auto_reconnect,
                        },
                    );
                    return;
                }
                Err(_) => {
                    warn!(%addr, "Handshake response timed out");
                    set_state(
                        &state_bg,
                        ConnectionState::Failed {
                            reason: "Handshake timed out waiting for Sender".to_string(),
                            was_auto_reconnect: is_auto_reconnect,
                        },
                    );
                    return;
                }
                _ => {
                    set_state(
                        &state_bg,
                        ConnectionState::Failed {
                            reason: "Unexpected handshake response".to_string(),
                            was_auto_reconnect: is_auto_reconnect,
                        },
                    );
                    return;
                }
            };

            // Save successful session for future auto-reconnect
            if let Ok(mut s) = session_bg.write() {
                *s = Some(LastSession {
                    sender_ip: sender_ip.clone(),
                    control_port,
                    video_port,
                    pairing_code,
                    host_name: host_name.clone(),
                });
            }

            set_state(
                &state_bg,
                ConnectionState::Connected {
                    host_name,
                    window_title,
                    sender_ip,
                    control_port,
                },
            );
            info!(%addr, local_udp_port, video_port, "Handshake accepted; waiting for video packets");

            // 4. Spawn UDP video receive + decode task (latest-frame-wins)
            let mut video_cancel = cancel_rx.clone();
            let video_task = tokio::spawn(async move {
                let mut buf = vec![0u8; 2048];
                let mut assembler = FrameAssembler::new();
                let mut win_start = Instant::now();
                let mut frames = 0u32;

                loop {
                    tokio::select! {
                        recv_res = udp_socket.recv_from(&mut buf) => {
                            if let Err(e) = &recv_res {
                                error!(error = %e, "Receiver UDP packet read failed");
                            }
                            if let Ok((len, peer)) = recv_res {
                                debug!(%peer, packet_size = len, "Video UDP packet received");
                                let parsed_chunk = parse_video_chunk(&buf[..len]);
                                if let Err(e) = &parsed_chunk {
                                    warn!(error = %e, "Invalid video UDP packet");
                                }
                                if let Ok((hdr, payload)) = parsed_chunk {
                                    if let Some(assembled) = assembler.push_chunk(hdr, payload) {
                                        let mut decoder = JpegDecoder::new(&assembled.jpeg_data);
                                        let decoded = decoder.decode();
                                        if decoded.is_err() {
                                            warn!(frame_id = assembled.frame_id, "JPEG frame decoding failed");
                                        }
                                        if let Ok(rgb) = decoded {
                                            if let Some(info) = decoder.info() {
                                                if let Ok(mut slot) = frame_bg.write() {
                                                    *slot = Some(DecodedFrame {
                                                        frame_id: assembled.frame_id,
                                                        width: info.width as usize,
                                                        height: info.height as usize,
                                                        rgb,
                                                    });
                                                }
                                                frames += 1;
                                            }
                                        }
                                    }
                                }
                            }
                            let elapsed = win_start.elapsed();
                            if elapsed >= Duration::from_secs(1) {
                                if let Ok(mut f) = fps_bg.write() {
                                    *f = frames as f32 / elapsed.as_secs_f32().max(0.001);
                                }
                                frames = 0;
                                win_start = Instant::now();
                            }
                        }
                        _ = video_cancel.changed() => {
                            if *video_cancel.borrow() {
                                break;
                            }
                        }
                    }
                }
            });

            // 5. TCP control + remote input send loop
            let mut heartbeat_tick = tokio::time::interval(Duration::from_secs(2));
            let start = Instant::now();

            loop {
                tokio::select! {
                    Some(ev) = input_rx.recv() => {
                        if write_control_message(&mut stream, &ControlMessage::Input(ev)).await.is_err() {
                            break;
                        }
                    }
                    _ = heartbeat_tick.tick() => {
                        let ts = start.elapsed().as_millis() as u64;
                        if write_control_message(&mut stream, &ControlMessage::Heartbeat { timestamp_ms: ts }).await.is_err() {
                            break;
                        }
                    }
                    _ = cancel_rx.changed() => {
                        if *cancel_rx.borrow() {
                            let _ = write_control_message(&mut stream, &ControlMessage::Disconnect {
                                reason: "User disconnected".to_string(),
                            }).await;
                            break;
                        }
                    }
                }
            }

            video_task.abort();
            if !*cancel_rx.borrow() {
                set_state(
                    &state_bg,
                    ConnectionState::Failed {
                        reason: "Disconnected from Sender (session ended or network lost)"
                            .to_string(),
                        was_auto_reconnect: false,
                    },
                );
            }
            debug!("Receiver session ended");
        });

        Self {
            cancel_tx,
            input_tx,
            state,
            latest_frame,
            fps,
            last_successful_session,
        }
    }

    /// Immediately cancels an in-flight connection / auto-reconnect or disconnects.
    pub fn cancel(&self) {
        let _ = self.cancel_tx.send(true);
        set_state(&self.state, ConnectionState::Cancelled);
    }

    /// Sends a normalized remote input event to the Sender.
    pub fn send_input(&self, mut event: RemoteInputEvent) {
        event.clamp_coords();
        let _ = self.input_tx.send(event);
    }

    pub fn state(&self) -> ConnectionState {
        self.state
            .read()
            .map(|s| s.clone())
            .unwrap_or(ConnectionState::Idle)
    }

    pub fn latest_frame(&self) -> Option<DecodedFrame> {
        self.latest_frame.read().ok().and_then(|f| f.clone())
    }

    pub fn fps(&self) -> f32 {
        self.fps.read().map(|f| *f).unwrap_or(0.0)
    }

    pub fn take_successful_session(&self) -> Option<LastSession> {
        self.last_successful_session
            .write()
            .ok()
            .and_then(|mut s| s.take())
    }
}

impl Drop for ReceiverHandle {
    fn drop(&mut self) {
        let _ = self.cancel_tx.send(true);
    }
}

fn set_state(state: &Arc<RwLock<ConnectionState>>, next: ConnectionState) {
    if let Ok(mut s) = state.write() {
        *s = next;
    }
}
