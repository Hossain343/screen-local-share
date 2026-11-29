use serde::{Deserialize, Serialize};

/// Mouse button identifier for remote pointer events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

/// Normalized interactive input event sent from a Receiver to the Sender.
///
/// Coordinates `x` and `y` are normalized to `[0.0, 1.0]` relative to the
/// shared window's client area so different screen resolutions and aspect
/// ratios (including mobile portrait/landscape) map accurately onto the
/// Sender's target window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum RemoteInputEvent {
    PointerMove {
        x: f32,
        y: f32,
    },
    PointerDown {
        x: f32,
        y: f32,
        button: MouseButton,
    },
    PointerUp {
        x: f32,
        y: f32,
        button: MouseButton,
    },
    /// Scroll wheel / two-finger gesture delta in logical ticks.
    Scroll {
        x: f32,
        y: f32,
        delta_x: f32,
        delta_y: f32,
    },
    /// Virtual key press using standard USB HID / platform-independent key name.
    KeyDown {
        key: String,
    },
    KeyUp {
        key: String,
    },
    /// Direct Unicode text input (ideal for mobile soft keyboards).
    TextInput {
        text: String,
    },
}

impl RemoteInputEvent {
    /// Clamps normalized coordinates into `[0.0, 1.0]`.
    pub fn clamp_coords(&mut self) {
        match self {
            RemoteInputEvent::PointerMove { x, y }
            | RemoteInputEvent::PointerDown { x, y, .. }
            | RemoteInputEvent::PointerUp { x, y, .. }
            | RemoteInputEvent::Scroll { x, y, .. } => {
                *x = x.clamp(0.0, 1.0);
                *y = y.clamp(0.0, 1.0);
            }
            RemoteInputEvent::KeyDown { .. }
            | RemoteInputEvent::KeyUp { .. }
            | RemoteInputEvent::TextInput { .. } => {}
        }
    }
}
