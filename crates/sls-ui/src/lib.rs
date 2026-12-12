use eframe::egui;
use sls_capture::{list_capture_targets, CaptureTarget};
use sls_net::{
    detect_local_lan_ip, list_local_lan_ips, run_discovery_listener, ConnectionState,
    DiscoveredHost, ReceiverHandle, SenderHandle,
};
use sls_protocol::{
    AppRole, AppSettings, MouseButton, Orientation, PairingPolicy, RemoteInputEvent,
};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, RwLock};
use tokio::sync::watch;

/// Optional platform callback invoked when the user toggles Portrait / Landscape
/// (wired to Android Activity orientation and iOS UIWindowScene geometry update).
pub type OrientationCallback = Arc<dyn Fn(Orientation) + Send + Sync>;

/// Which numeric/IP field is currently being edited via the built-in touch keypad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveKeypadField {
    None,
    ReceiverIp,
    ReceiverPort,
    ReceiverCode,
    SettingsIp,
}

pub struct ScreenLocalShareApp {
    rt: tokio::runtime::Runtime,
    role: AppRole,
    show_settings: bool,
    settings: AppSettings,
    status_notice: Option<String>,
    active_keypad: ActiveKeypadField,

    // Sender state
    local_lan_ip: String,
    all_lan_ips: Vec<String>,
    capture_targets: Vec<CaptureTarget>,
    selected_target_idx: usize,
    sender_handle: Option<SenderHandle>,

    // Receiver state
    receiver_handle: Option<ReceiverHandle>,
    input_ip: String,
    input_port: String,
    input_code: String,
    text_input_buf: String,
    auto_reconnect_attempted: bool,
    video_texture: Option<egui::TextureHandle>,
    last_rendered_frame_id: u32,

    // Discovery state
    discovered_hosts: Arc<RwLock<HashMap<IpAddr, DiscoveredHost>>>,
    discovery_shutdown_tx: Option<watch::Sender<bool>>,

    // Mobile orientation hook
    on_orientation_change: Option<OrientationCallback>,
}

impl ScreenLocalShareApp {
    pub fn new(on_orientation_change: Option<OrientationCallback>) -> Self {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(4)
            .build()
            .expect("Failed to create Tokio runtime");

        let settings = AppSettings::load();
        let input_ip = settings.manual_sender_ip.clone();
        let input_port = settings.control_port.to_string();
        let input_code = settings
            .last_session
            .as_ref()
            .map(|s| s.pairing_code.clone())
            .unwrap_or_default();

        let capture_targets = list_capture_targets();

        Self {
            rt,
            role: AppRole::Unselected,
            show_settings: false,
            settings,
            status_notice: None,
            active_keypad: ActiveKeypadField::None,
            local_lan_ip: detect_local_lan_ip(),
            all_lan_ips: list_local_lan_ips(),
            capture_targets,
            selected_target_idx: 0,
            sender_handle: None,
            receiver_handle: None,
            input_ip,
            input_port,
            input_code,
            text_input_buf: String::new(),
            auto_reconnect_attempted: false,
            video_texture: None,
            last_rendered_frame_id: 0,
            discovered_hosts: Arc::new(RwLock::new(HashMap::new())),
            discovery_shutdown_tx: None,
            on_orientation_change,
        }
    }

    fn switch_role(&mut self, next_role: AppRole) {
        if self.role == next_role {
            return;
        }
        // Cleanly tear down previous role
        if let Some(s) = self.sender_handle.take() {
            s.stop();
        }
        if let Some(r) = self.receiver_handle.take() {
            r.cancel();
        }
        self.stop_discovery();
        self.video_texture = None;
        self.last_rendered_frame_id = 0;
        self.role = next_role;
        self.show_settings = false;

        match next_role {
            AppRole::Sender => {
                self.capture_targets = list_capture_targets();
                self.selected_target_idx = 0;
            }
            AppRole::Receiver => {
                self.auto_reconnect_attempted = false;
                if self.settings.enable_discovery {
                    self.start_discovery();
                }
                self.try_auto_reconnect_last_session();
            }
            AppRole::Unselected => {}
        }
    }

    fn start_discovery(&mut self) {
        self.stop_discovery();
        let (tx, rx) = watch::channel(false);
        self.discovery_shutdown_tx = Some(tx);
        let hosts = Arc::clone(&self.discovered_hosts);
        let port = self.settings.discovery_port;
        self.rt.spawn(run_discovery_listener(port, hosts, rx));
    }

    fn stop_discovery(&mut self) {
        if let Some(tx) = self.discovery_shutdown_tx.take() {
            let _ = tx.send(true);
        }
    }

    fn try_auto_reconnect_last_session(&mut self) {
        if self.auto_reconnect_attempted || !self.settings.auto_reconnect_last_session {
            return;
        }
        self.auto_reconnect_attempted = true;
        if let Some(last) = self.settings.last_session.clone() {
            self.input_ip = last.sender_ip.clone();
            self.input_port = last.control_port.to_string();
            self.input_code = last.pairing_code.clone();
            let handle = ReceiverHandle::connect(
                self.rt.handle(),
                last.sender_ip,
                last.control_port,
                last.pairing_code,
                device_client_name(),
                self.settings.connect_timeout_ms,
                true,
            );
            self.receiver_handle = Some(handle);
        }
    }

    fn toggle_orientation(&mut self) {
        self.settings.orientation = self.settings.orientation.toggle();
        let _ = self.settings.save();
        if let Some(cb) = &self.on_orientation_change {
            cb(self.settings.orientation);
        }
    }

    fn draw_top_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            #[cfg(any(target_os = "android", target_os = "ios"))]
            ui.add_space(34.0);
            ui.horizontal_wrapped(|ui| {
                ui.strong("Screen Local Share");
                ui.separator();

                if ui
                    .selectable_label(self.role == AppRole::Sender, "Sender")
                    .clicked()
                {
                    self.switch_role(AppRole::Sender);
                }
                if ui
                    .selectable_label(self.role == AppRole::Receiver, "Receiver")
                    .clicked()
                {
                    self.switch_role(AppRole::Receiver);
                }

                ui.separator();
                if ui
                    .selectable_label(self.show_settings, "Settings")
                    .clicked()
                {
                    self.show_settings = !self.show_settings;
                }

                if self.role == AppRole::Receiver {
                    ui.separator();
                    let orient_label = format!("Rotate: {}", self.settings.orientation.label());
                    if ui.button(orient_label).clicked() {
                        self.toggle_orientation();
                    }
                }
            });
        });
    }

    fn draw_role_selection(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(32.0);
            ui.heading("Select Mode");
            ui.add_space(8.0);
            ui.label("Ultra-low-latency LAN window sharing & remote input control (zero cloud).");
            ui.add_space(24.0);

            if ui
                .add_sized(
                    [280.0, 56.0],
                    egui::Button::new("Sender\nShare a window & accept remote input"),
                )
                .clicked()
            {
                self.switch_role(AppRole::Sender);
            }
            ui.add_space(12.0);
            if ui
                .add_sized(
                    [280.0, 56.0],
                    egui::Button::new("Receiver\nConnect with 4-digit code & control"),
                )
                .clicked()
            {
                self.switch_role(AppRole::Receiver);
            }
            ui.add_space(16.0);
            if ui.button("Open Network & Discovery Settings").clicked() {
                self.show_settings = true;
            }
        });
    }

    fn draw_sender_view(&mut self, ui: &mut egui::Ui) {
        ui.heading("Sender Mode");
        ui.add_space(8.0);

        let is_running = self
            .sender_handle
            .as_ref()
            .map(|h| h.snapshot().running)
            .unwrap_or(false);

        ui.horizontal(|ui| {
            ui.label("Target Window / Screen:");
            let selected_title = self
                .capture_targets
                .get(self.selected_target_idx)
                .map(|t| t.title.clone())
                .unwrap_or_else(|| "None".to_string());

            egui::ComboBox::from_id_salt("capture_target_combo")
                .selected_text(selected_title)
                .show_ui(ui, |ui| {
                    for (idx, target) in self.capture_targets.iter().enumerate() {
                        ui.selectable_value(&mut self.selected_target_idx, idx, &target.title);
                    }
                });

            if ui.button("Refresh Windows").clicked() && !is_running {
                self.capture_targets = list_capture_targets();
                self.selected_target_idx = 0;
            }
        });

        ui.add_space(10.0);

        if !is_running {
            if ui
                .add_sized([220.0, 40.0], egui::Button::new("Start Sharing Session"))
                .clicked()
            {
                if let Some(target) = self.capture_targets.get(self.selected_target_idx).cloned() {
                    let handle =
                        SenderHandle::start(self.rt.handle(), target, self.settings.clone());
                    self.sender_handle = Some(handle);
                }
            }
        } else if ui
            .add_sized([220.0, 40.0], egui::Button::new("Stop Sharing Session"))
            .clicked()
        {
            if let Some(h) = self.sender_handle.take() {
                h.stop();
            }
        }

        if let Some(handle) = &self.sender_handle {
            let snap = handle.snapshot();
            ui.add_space(14.0);
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    ui.label("4-Digit Pairing Code:");
                    ui.heading(
                        egui::RichText::new(&snap.pairing_code)
                            .strong()
                            .size(32.0)
                            .color(egui::Color32::from_rgb(80, 210, 120)),
                    );
                });
                ui.label(format!(
                    "Primary LAN IP: {} | Control TCP: {} (enter this port on Receiver)",
                    self.local_lan_ip, snap.control_port
                ));
                if self.all_lan_ips.len() > 1 {
                    ui.label(format!(
                        "All Local IPs (use 192.168.x.x if VPN is active): {}",
                        self.all_lan_ips.join(", ")
                    ));
                }
                ui.label(format!(
                    "Sharing: {} | Video UDP: {}",
                    snap.target_title, snap.video_port
                ));
                ui.label(format!(
                    "Live Stream: {:.1} FPS | {} kbps | Connected Clients: {}/{}",
                    snap.current_fps,
                    snap.bitrate_kbps,
                    snap.clients.len(),
                    self.settings.max_clients
                ));
                if let Some(err) = &snap.last_error {
                    ui.colored_label(egui::Color32::RED, format!("Error: {err}"));
                }
            });

            ui.add_space(10.0);
            ui.strong("Connected Clients (Multi-Client Active):");
            if snap.clients.is_empty() {
                ui.label("Waiting for Receiver clients to connect...");
            } else {
                for client in &snap.clients {
                    ui.label(format!(
                        "• #{} {} — TCP {} | UDP {}",
                        client.id, client.name, client.tcp_addr, client.video_udp_addr
                    ));
                }
            }
        }
    }

    fn draw_receiver_view(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        // Persist newly successful session into settings.json
        if let Some(handle) = &self.receiver_handle {
            if let Some(sess) = handle.take_successful_session() {
                self.settings.last_session = Some(sess);
                let _ = self.settings.save();
            }
        }

        let state = self
            .receiver_handle
            .as_ref()
            .map(|h| h.state())
            .unwrap_or(ConnectionState::Idle);

        // If connected, render the live interactive viewport full-bleed
        if let ConnectionState::Connected {
            host_name,
            window_title,
            sender_ip,
            ..
        } = &state
        {
            self.draw_live_viewport(ctx, ui, host_name, window_title, sender_ip);
            return;
        }

        ui.heading("Receiver Mode");
        ui.add_space(6.0);

        // Explicit Auto-Reconnect / Connecting status banner with immediate Cancel button
        match &state {
            ConnectionState::AutoReconnecting { target, started_at } => {
                ui.group(|ui| {
                    ui.colored_label(
                        egui::Color32::YELLOW,
                        format!(
                            "Auto-reconnecting to last session ({target})... ({:.1}s)",
                            started_at.elapsed().as_secs_f32()
                        ),
                    );
                    if ui
                        .button("Cancel Auto-Reconnect & Enter New Code")
                        .clicked()
                    {
                        if let Some(h) = self.receiver_handle.take() {
                            h.cancel();
                        }
                    }
                });
                ui.add_space(8.0);
            }
            ConnectionState::Connecting { target } | ConnectionState::Authenticating { target } => {
                ui.group(|ui| {
                    ui.label(format!("Connecting / Handshaking with {target}..."));
                    if ui.button("Cancel").clicked() {
                        if let Some(h) = self.receiver_handle.take() {
                            h.cancel();
                        }
                    }
                });
                ui.add_space(8.0);
            }
            ConnectionState::Failed {
                reason,
                was_auto_reconnect,
            } => {
                ui.group(|ui| {
                    let prefix = if *was_auto_reconnect {
                        "Auto-reconnect to last session failed: "
                    } else {
                        "Connection failed: "
                    };
                    ui.colored_label(egui::Color32::LIGHT_RED, format!("{prefix}{reason}"));
                    ui.label("You can enter a new 4-digit code / IP below or pick a discovered LAN host.");
                });
                ui.add_space(8.0);
            }
            ConnectionState::Cancelled => {
                ui.colored_label(
                    egui::Color32::LIGHT_BLUE,
                    "Previous connection attempt cancelled. Ready for a new host or 4-digit code.",
                );
                ui.add_space(8.0);
            }
            _ => {}
        }

        // Manual IP + 4-digit code form (always available as fallback)
        ui.group(|ui| {
            ui.strong("Connect to Sender");
            egui::Grid::new("receiver_connect_grid")
                .num_columns(3)
                .spacing([8.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Sender IP:");
                    let ip_resp =
                        ui.add(egui::TextEdit::singleline(&mut self.input_ip).desired_width(155.0));
                    if ip_resp.gained_focus() || ip_resp.clicked() {
                        self.active_keypad = ActiveKeypadField::ReceiverIp;
                    }
                    if ui.button("Keypad").clicked() {
                        self.active_keypad = ActiveKeypadField::ReceiverIp;
                    }
                    ui.end_row();

                    ui.label("Control Port (45820):");
                    let port_resp = ui
                        .add(egui::TextEdit::singleline(&mut self.input_port).desired_width(155.0));
                    if port_resp.gained_focus() || port_resp.clicked() {
                        self.active_keypad = ActiveKeypadField::ReceiverPort;
                    }
                    if ui.button("Keypad").clicked() {
                        self.active_keypad = ActiveKeypadField::ReceiverPort;
                    }
                    ui.end_row();

                    ui.label("4-Digit Code:");
                    let code_resp = ui
                        .add(egui::TextEdit::singleline(&mut self.input_code).desired_width(155.0));
                    if code_resp.gained_focus() || code_resp.clicked() {
                        self.active_keypad = ActiveKeypadField::ReceiverCode;
                    }
                    if ui.button("Keypad").clicked() {
                        self.active_keypad = ActiveKeypadField::ReceiverCode;
                    }
                    ui.end_row();
                });

            if matches!(
                self.active_keypad,
                ActiveKeypadField::ReceiverIp
                    | ActiveKeypadField::ReceiverPort
                    | ActiveKeypadField::ReceiverCode
            ) {
                ui.add_space(6.0);
                self.draw_touch_keypad(ui);
            }

            ui.add_space(6.0);
            if ui
                .add_sized([180.0, 40.0], egui::Button::new("Connect"))
                .clicked()
            {
                self.active_keypad = ActiveKeypadField::None;
                if let Some(prev) = self.receiver_handle.take() {
                    prev.cancel();
                }
                let port = self
                    .input_port
                    .trim()
                    .parse::<u16>()
                    .unwrap_or(self.settings.control_port);
                self.settings.manual_sender_ip = self.input_ip.trim().to_string();
                let _ = self.settings.save();

                let handle = ReceiverHandle::connect(
                    self.rt.handle(),
                    self.input_ip.trim().to_string(),
                    port,
                    self.input_code.trim().to_string(),
                    device_client_name(),
                    self.settings.connect_timeout_ms,
                    false,
                );
                self.receiver_handle = Some(handle);
            }
        });

        ui.add_space(10.0);

        // Discovered LAN Hosts list
        ui.group(|ui| {
            ui.strong("Discovered Senders on LAN");
            if !self.settings.enable_discovery {
                ui.label("LAN discovery is disabled in Settings. Use direct IP above.");
            } else {
                let hosts: Vec<DiscoveredHost> = self
                    .discovered_hosts
                    .read()
                    .map(|m| m.values().cloned().collect())
                    .unwrap_or_default();

                if hosts.is_empty() {
                    ui.label("Scanning local network for active Senders...");
                } else {
                    for host in hosts {
                        ui.horizontal(|ui| {
                            ui.label(format!(
                                "{} ({}) — {} [port {}]",
                                host.host_name, host.ip, host.window_title, host.control_port
                            ));
                            if ui.button("Select").clicked() {
                                self.input_ip = host.ip.to_string();
                                self.input_port = host.control_port.to_string();
                            }
                        });
                    }
                }
            }
        });
    }

    fn draw_live_viewport(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        host_name: &str,
        window_title: &str,
        sender_ip: &str,
    ) {
        let Some(handle) = &self.receiver_handle else {
            return;
        };

        let fps = handle.fps();

        // Compact control strip above the shared screen
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!("{host_name} ({sender_ip}) — {window_title}"));
            ui.label(format!("| {:.1} FPS", fps));
            if ui.button("Disconnect").clicked() {
                if let Some(h) = self.receiver_handle.take() {
                    h.cancel();
                }
                self.video_texture = None;
                self.last_rendered_frame_id = 0;
                return;
            }
            ui.separator();
            ui.label("Text:");
            let resp = ui.add(
                egui::TextEdit::singleline(&mut self.text_input_buf)
                    .desired_width(140.0)
                    .hint_text("Type & press Enter"),
            );
            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                let text = std::mem::take(&mut self.text_input_buf);
                if !text.is_empty() {
                    if let Some(h) = &self.receiver_handle {
                        h.send_input(RemoteInputEvent::TextInput { text });
                    }
                }
            }
        });

        let Some(handle) = &self.receiver_handle else {
            return;
        };

        // Upload newest decoded frame to GPU texture
        if let Some(frame) = handle.latest_frame() {
            if frame.frame_id != self.last_rendered_frame_id {
                let color_image =
                    egui::ColorImage::from_rgb([frame.width, frame.height], &frame.rgb);
                match &mut self.video_texture {
                    Some(tex) => tex.set(color_image, egui::TextureOptions::LINEAR),
                    None => {
                        self.video_texture = Some(ctx.load_texture(
                            "remote_video_frame",
                            color_image,
                            egui::TextureOptions::LINEAR,
                        ));
                    }
                }
                self.last_rendered_frame_id = frame.frame_id;
            }
        }

        if let Some(tex) = &self.video_texture {
            let avail = ui.available_size();
            let tex_size = tex.size_vec2();
            let scale = (avail.x / tex_size.x).min(avail.y / tex_size.y).max(0.05);
            let display_size = tex_size * scale;

            let (rect, response) =
                ui.allocate_exact_size(display_size, egui::Sense::click_and_drag());
            ui.painter().image(
                tex.id(),
                rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );

            // Map pointer / touch / drag / scroll events into normalized [0.0..1.0] coords
            let to_norm = |pos: egui::Pos2| -> (f32, f32) {
                let nx = (pos.x - rect.min.x) / rect.width().max(1.0);
                let ny = (pos.y - rect.min.y) / rect.height().max(1.0);
                (nx.clamp(0.0, 1.0), ny.clamp(0.0, 1.0))
            };

            if let Some(pos) = response.hover_pos() {
                let (x, y) = to_norm(pos);
                let scroll = ui.input(|i| i.smooth_scroll_delta);
                if scroll.x.abs() > 0.5 || scroll.y.abs() > 0.5 {
                    handle.send_input(RemoteInputEvent::Scroll {
                        x,
                        y,
                        delta_x: scroll.x / 40.0,
                        delta_y: scroll.y / 40.0,
                    });
                }
            }

            if response.drag_started_by(egui::PointerButton::Primary) {
                if let Some(pos) = response.interact_pointer_pos() {
                    let (x, y) = to_norm(pos);
                    handle.send_input(RemoteInputEvent::PointerDown {
                        x,
                        y,
                        button: MouseButton::Left,
                    });
                }
            } else if response.dragged_by(egui::PointerButton::Primary) {
                if let Some(pos) = response.interact_pointer_pos() {
                    let (x, y) = to_norm(pos);
                    handle.send_input(RemoteInputEvent::PointerMove { x, y });
                }
            } else if response.drag_stopped_by(egui::PointerButton::Primary) {
                if let Some(pos) = response.interact_pointer_pos() {
                    let (x, y) = to_norm(pos);
                    handle.send_input(RemoteInputEvent::PointerUp {
                        x,
                        y,
                        button: MouseButton::Left,
                    });
                }
            } else if response.clicked_by(egui::PointerButton::Primary) {
                if let Some(pos) = response.interact_pointer_pos() {
                    let (x, y) = to_norm(pos);
                    handle.send_input(RemoteInputEvent::PointerDown {
                        x,
                        y,
                        button: MouseButton::Left,
                    });
                    handle.send_input(RemoteInputEvent::PointerUp {
                        x,
                        y,
                        button: MouseButton::Left,
                    });
                }
            } else if response.secondary_clicked() {
                if let Some(pos) = response.interact_pointer_pos() {
                    let (x, y) = to_norm(pos);
                    handle.send_input(RemoteInputEvent::PointerDown {
                        x,
                        y,
                        button: MouseButton::Right,
                    });
                    handle.send_input(RemoteInputEvent::PointerUp {
                        x,
                        y,
                        button: MouseButton::Right,
                    });
                }
            }
        } else {
            ui.centered_and_justified(|ui| {
                ui.label("Connected! Waiting for first video frame...");
            });
        }
    }

    fn draw_settings_view(&mut self, ui: &mut egui::Ui) {
        ui.heading("Network, Discovery & Handshake Settings");
        ui.add_space(8.0);

        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::Grid::new("settings_grid")
                .num_columns(2)
                .spacing([14.0, 8.0])
                .show(ui, |ui| {
                    ui.label("Manual Sender IP:");
                    ui.horizontal(|ui| {
                        let resp = ui.text_edit_singleline(&mut self.settings.manual_sender_ip);
                        if resp.gained_focus() || resp.clicked() {
                            self.active_keypad = ActiveKeypadField::SettingsIp;
                        }
                        if ui.button("Keypad").clicked() {
                            self.active_keypad = ActiveKeypadField::SettingsIp;
                        }
                    });
                    ui.end_row();

                    ui.label("Control TCP Port:");
                    ui.add(
                        egui::DragValue::new(&mut self.settings.control_port).range(1024..=65535),
                    );
                    ui.end_row();

                    ui.label("Video UDP Port:");
                    ui.add(egui::DragValue::new(&mut self.settings.video_port).range(1024..=65535));
                    ui.end_row();

                    ui.label("Discovery UDP Broadcast Port:");
                    ui.add(
                        egui::DragValue::new(&mut self.settings.discovery_port).range(1024..=65535),
                    );
                    ui.end_row();

                    ui.label("Enable LAN Broadcast Discovery:");
                    ui.checkbox(&mut self.settings.enable_discovery, "Enabled");
                    ui.end_row();

                    ui.label("Handshake / Connect Timeout (ms):");
                    ui.add(
                        egui::DragValue::new(&mut self.settings.connect_timeout_ms)
                            .range(500..=30_000)
                            .speed(100),
                    );
                    ui.end_row();

                    ui.label("Target Frame Rate (FPS):");
                    ui.add(egui::Slider::new(&mut self.settings.target_fps, 10..=120));
                    ui.end_row();

                    ui.label("JPEG Quality:");
                    ui.add(egui::Slider::new(&mut self.settings.jpeg_quality, 15..=95));
                    ui.end_row();

                    ui.label("Max Bitrate Cap (kbps, 0=unlimited):");
                    ui.add(
                        egui::DragValue::new(&mut self.settings.max_bitrate_kbps)
                            .range(0..=100_000)
                            .speed(500),
                    );
                    ui.end_row();

                    ui.label("Max Simultaneous Clients:");
                    ui.add(egui::Slider::new(&mut self.settings.max_clients, 1..=32));
                    ui.end_row();

                    ui.label("Pairing / Handshake Policy:");
                    ui.horizontal(|ui| {
                        ui.selectable_value(
                            &mut self.settings.pairing_policy,
                            PairingPolicy::Require4DigitCode,
                            "Require 4-Digit Code",
                        );
                        ui.selectable_value(
                            &mut self.settings.pairing_policy,
                            PairingPolicy::OpenLan,
                            "Open LAN (No Code)",
                        );
                    });
                    ui.end_row();

                    ui.label("Auto-Reconnect Last Session:");
                    ui.checkbox(
                        &mut self.settings.auto_reconnect_last_session,
                        "Try last address first (cancelable)",
                    );
                    ui.end_row();

                    ui.label("Preferred Mobile Orientation:");
                    ui.horizontal(|ui| {
                        if ui
                            .selectable_label(
                                self.settings.orientation == Orientation::Portrait,
                                Orientation::Portrait.label(),
                            )
                            .clicked()
                        {
                            self.settings.orientation = Orientation::Portrait;
                            if let Some(cb) = &self.on_orientation_change {
                                cb(Orientation::Portrait);
                            }
                        }
                        if ui
                            .selectable_label(
                                self.settings.orientation == Orientation::Landscape,
                                Orientation::Landscape.label(),
                            )
                            .clicked()
                        {
                            self.settings.orientation = Orientation::Landscape;
                            if let Some(cb) = &self.on_orientation_change {
                                cb(Orientation::Landscape);
                            }
                        }
                    });
                    ui.end_row();
                });

            if self.active_keypad == ActiveKeypadField::SettingsIp {
                ui.add_space(8.0);
                self.draw_touch_keypad(ui);
            }

            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.button("Save Settings").clicked() {
                    self.input_ip = self.settings.manual_sender_ip.clone();
                    self.input_port = self.settings.control_port.to_string();
                    self.active_keypad = ActiveKeypadField::None;
                    match self.settings.save() {
                        Ok(()) => self.status_notice = Some("Settings saved.".to_string()),
                        Err(e) => self.status_notice = Some(format!("Save failed: {e}")),
                    }
                }
                if ui.button("Reset to Defaults").clicked() {
                    self.settings = AppSettings::default();
                    let _ = self.settings.save();
                    self.status_notice = Some("Settings reset to defaults.".to_string());
                }
                if ui.button("Close Settings").clicked() {
                    self.active_keypad = ActiveKeypadField::None;
                    self.show_settings = false;
                }
            });

            if let Some(notice) = &self.status_notice {
                ui.add_space(6.0);
                ui.label(notice);
            }
        });
    }

    fn draw_touch_keypad(&mut self, ui: &mut egui::Ui) {
        let (label, allow_dot, max_len) = match self.active_keypad {
            ActiveKeypadField::ReceiverIp => ("Editing Sender IP", true, 45),
            ActiveKeypadField::ReceiverPort => ("Editing Control Port", false, 5),
            ActiveKeypadField::ReceiverCode => ("Editing 4-Digit Code", false, 4),
            ActiveKeypadField::SettingsIp => ("Editing Manual Sender IP", true, 45),
            ActiveKeypadField::None => return,
        };

        let target: &mut String = match self.active_keypad {
            ActiveKeypadField::ReceiverIp => &mut self.input_ip,
            ActiveKeypadField::ReceiverPort => &mut self.input_port,
            ActiveKeypadField::ReceiverCode => &mut self.input_code,
            ActiveKeypadField::SettingsIp => &mut self.settings.manual_sender_ip,
            ActiveKeypadField::None => return,
        };

        let mut close_keypad = false;
        ui.group(|ui| {
            ui.horizontal(|ui| {
                ui.strong(label);
                ui.separator();
                ui.monospace(target.as_str());
            });
            ui.add_space(4.0);
            let btn_size = egui::vec2(58.0, 42.0);
            for row in [["1", "2", "3"], ["4", "5", "6"], ["7", "8", "9"]] {
                ui.horizontal(|ui| {
                    for key in row {
                        if ui.add_sized(btn_size, egui::Button::new(key)).clicked()
                            && target.len() < max_len
                        {
                            target.push_str(key);
                        }
                    }
                });
            }
            ui.horizontal(|ui| {
                if allow_dot {
                    if ui.add_sized(btn_size, egui::Button::new(".")).clicked()
                        && target.len() < max_len
                    {
                        target.push('.');
                    }
                } else if ui.add_sized(btn_size, egui::Button::new("Clear")).clicked() {
                    target.clear();
                }

                if ui.add_sized(btn_size, egui::Button::new("0")).clicked()
                    && target.len() < max_len
                {
                    target.push('0');
                }
                if ui.add_sized(btn_size, egui::Button::new("Del")).clicked() {
                    target.pop();
                }
            });
            ui.horizontal(|ui| {
                if allow_dot
                    && ui
                        .add_sized([88.0, 36.0], egui::Button::new("Clear"))
                        .clicked()
                {
                    target.clear();
                }
                if ui
                    .add_sized([88.0, 36.0], egui::Button::new("Done"))
                    .clicked()
                {
                    close_keypad = true;
                }
            });
        });

        if close_keypad {
            self.active_keypad = ActiveKeypadField::None;
        }
    }
}

impl eframe::App for ScreenLocalShareApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.draw_top_bar(ctx);

        egui::CentralPanel::default().show(ctx, |ui| {
            if self.show_settings {
                self.draw_settings_view(ui);
            } else {
                match self.role {
                    AppRole::Unselected => self.draw_role_selection(ui),
                    AppRole::Sender => self.draw_sender_view(ui),
                    AppRole::Receiver => self.draw_receiver_view(ctx, ui),
                }
            }
        });

        // Keep UI responsive during active streaming, discovery, or reconnects
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
    }
}

fn device_client_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| {
            #[cfg(target_os = "android")]
            {
                "Android-Receiver".to_string()
            }
            #[cfg(target_os = "ios")]
            {
                "iOS-Receiver".to_string()
            }
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            {
                "LAN-Receiver".to_string()
            }
        })
}
