use jpeg_encoder::{ColorType, Encoder};
use sls_protocol::RemoteInputEvent;
use thiserror::Error;

#[cfg(target_os = "windows")]
mod windows_impl;

#[cfg(target_os = "android")]
mod android_impl;

#[cfg(all(not(target_os = "windows"), not(target_os = "android")))]
mod fallback_impl;

#[derive(Debug, Error)]
pub enum CaptureError {
    #[error("target window is no longer available")]
    WindowNotFound,
    #[error("capture failed: {0}")]
    Backend(String),
    #[error("jpeg encoding failed: {0}")]
    Encode(String),
}

/// Describes a capturable window or display on the Sender machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureTarget {
    /// Platform handle (HWND cast to `isize` on Windows; `0` = Primary Screen).
    pub id: isize,
    pub title: String,
    pub is_full_screen: bool,
}

/// Raw RGB24 frame captured from the target window or screen.
#[derive(Debug, Clone)]
pub struct CapturedFrame {
    pub width: u16,
    pub height: u16,
    /// Tightly packed RGB24 pixels (`width * height * 3` bytes).
    pub rgb: Vec<u8>,
}

/// Encodes an RGB24 frame into JPEG bytes using the pure-Rust `jpeg-encoder`.
pub fn encode_jpeg(frame: &CapturedFrame, quality: u8) -> Result<Vec<u8>, CaptureError> {
    let q = quality.clamp(10, 95);
    let mut out = Vec::with_capacity((frame.width as usize * frame.height as usize) / 4);
    let encoder = Encoder::new(&mut out, q);
    encoder
        .encode(&frame.rgb, frame.width, frame.height, ColorType::Rgb)
        .map_err(|e| CaptureError::Encode(e.to_string()))?;
    Ok(out)
}

/// Lists all capturable windows plus the primary display.
pub fn list_capture_targets() -> Vec<CaptureTarget> {
    #[cfg(target_os = "windows")]
    {
        windows_impl::list_capture_targets()
    }
    #[cfg(target_os = "android")]
    {
        android_impl::list_capture_targets()
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "android")))]
    {
        fallback_impl::list_capture_targets()
    }
}

/// Captures a single RGB24 frame from the chosen target.
pub fn capture_frame(target: &CaptureTarget) -> Result<CapturedFrame, CaptureError> {
    #[cfg(target_os = "windows")]
    {
        windows_impl::capture_frame(target)
    }
    #[cfg(target_os = "android")]
    {
        android_impl::capture_frame(target)
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "android")))]
    {
        fallback_impl::capture_frame(target)
    }
}

/// Injects a normalized remote input event into the target window/screen.
pub fn inject_input(target: &CaptureTarget, event: &RemoteInputEvent) -> Result<(), CaptureError> {
    #[cfg(target_os = "windows")]
    {
        windows_impl::inject_input(target, event)
    }
    #[cfg(target_os = "android")]
    {
        android_impl::inject_input(target, event)
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "android")))]
    {
        fallback_impl::inject_input(target, event)
    }
}

/// Receives the latest RGB frame from the Android MediaProjection host.
#[cfg(target_os = "android")]
pub fn android_set_frame(width: u16, height: u16, rgb: Vec<u8>) {
    android_impl::set_frame(width, height, rgb);
}
