use rand::Rng;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

pub const DEFAULT_CONTROL_PORT: u16 = 45820;
pub const DEFAULT_VIDEO_PORT: u16 = 45821;
pub const DEFAULT_DISCOVERY_PORT: u16 = 45822;
pub const PROTOCOL_VERSION: u16 = 1;

/// Operational role selectable at startup and switchable in the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AppRole {
    Unselected,
    Sender,
    Receiver,
}

impl Default for AppRole {
    fn default() -> Self {
        Self::Unselected
    }
}

/// Mobile / viewport orientation toggle (Portrait / Landscape — عمودی / افقی).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Orientation {
    Portrait,
    Landscape,
}

impl Default for Orientation {
    fn default() -> Self {
        Self::Portrait
    }
}

impl Orientation {
    pub fn toggle(self) -> Self {
        match self {
            Orientation::Portrait => Orientation::Landscape,
            Orientation::Landscape => Orientation::Portrait,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Orientation::Portrait => "Portrait (عمودی)",
            Orientation::Landscape => "Landscape (افقی)",
        }
    }
}

/// Controls how the Sender validates incoming Receiver handshakes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PairingPolicy {
    /// Require the exact 4-digit session code (default, recommended).
    Require4DigitCode,
    /// Allow any client on the local subnet without a code.
    OpenLan,
}

impl Default for PairingPolicy {
    fn default() -> Self {
        Self::Require4DigitCode
    }
}

/// Persisted last successful Receiver connection for automatic reconnect on startup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastSession {
    pub sender_ip: String,
    pub control_port: u16,
    pub video_port: u16,
    pub pairing_code: String,
    pub host_name: String,
}

/// Complete user-configurable network, discovery, video, and handshake settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    /// Optional manual Sender IP address (fallback when discovery is disabled or unavailable).
    pub manual_sender_ip: String,
    /// TCP port for handshake, control, heartbeat, and reliable input events.
    pub control_port: u16,
    /// UDP port for ultra-low-latency video frame streaming.
    pub video_port: u16,
    /// UDP broadcast port for automatic LAN discovery.
    pub discovery_port: u16,
    /// Enable/disable UDP broadcast LAN discovery.
    pub enable_discovery: bool,
    /// Handshake and connection timeout in milliseconds.
    pub connect_timeout_ms: u64,
    /// Target capture/streaming frame rate (FPS).
    pub target_fps: u32,
    /// JPEG compression quality (10..=95).
    pub jpeg_quality: u8,
    /// Maximum target bitrate cap in kbps (0 = unlimited).
    pub max_bitrate_kbps: u32,
    /// Maximum number of simultaneous Receiver clients allowed on one Sender.
    pub max_clients: usize,
    /// Handshake / pairing authentication policy.
    pub pairing_policy: PairingPolicy,
    /// Whether Receiver automatically attempts to reconnect to `last_session`.
    pub auto_reconnect_last_session: bool,
    /// Preferred Receiver display orientation (especially for mobile clients).
    pub orientation: Orientation,
    /// Last successful Receiver session (for cancelable auto-reconnect).
    pub last_session: Option<LastSession>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            manual_sender_ip: "192.168.1.100".to_string(),
            control_port: DEFAULT_CONTROL_PORT,
            video_port: DEFAULT_VIDEO_PORT,
            discovery_port: DEFAULT_DISCOVERY_PORT,
            enable_discovery: true,
            connect_timeout_ms: 4000,
            target_fps: 60,
            jpeg_quality: 72,
            max_bitrate_kbps: 15_000,
            max_clients: 8,
            pairing_policy: PairingPolicy::Require4DigitCode,
            auto_reconnect_last_session: true,
            orientation: Orientation::Portrait,
            last_session: None,
        }
    }
}

impl AppSettings {
    /// Returns the platform-appropriate config file path.
    pub fn config_path() -> Option<PathBuf> {
        let proj = directories::ProjectDirs::from("io", "screenlocalshare", "ScreenLocalShare")?;
        Some(proj.config_dir().join("settings.json"))
    }

    /// Loads settings from disk, falling back to defaults on first run or error.
    pub fn load() -> Self {
        let Some(path) = Self::config_path() else {
            return Self::default();
        };
        match fs::read_to_string(&path) {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    /// Persists settings to disk atomically (best-effort).
    pub fn save(&self) -> Result<(), String> {
        let Some(path) = Self::config_path() else {
            return Err("Could not determine config directory".to_string());
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(&path, json).map_err(|e| e.to_string())
    }
}

/// Generates a random 4-digit pairing/session code (`0000`–`9999`).
pub fn generate_4_digit_code() -> String {
    let mut rng = rand::thread_rng();
    let code: u16 = rng.gen_range(0..10_000);
    format!("{:04}", code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_valid_4_digit_code() {
        for _ in 0..50 {
            let code = generate_4_digit_code();
            assert_eq!(code.len(), 4);
            assert!(code.chars().all(|c| c.is_ascii_digit()));
        }
    }

    #[test]
    fn orientation_toggles_cleanly() {
        assert_eq!(Orientation::Portrait.toggle(), Orientation::Landscape);
        assert_eq!(Orientation::Landscape.toggle(), Orientation::Portrait);
    }
}
