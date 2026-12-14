use jpeg_encoder::{ColorType, Encoder};
use sls_protocol::RemoteInputEvent;
use thiserror::Error;

#[cfg(target_os = "android")]
mod android_impl;
#[cfg(all(not(target_os = "windows"), not(target_os = "android")))]
mod fallback_impl;
#[cfg(target_os = "windows")]
mod windows_impl;

#[derive(Debug, Error)]
pub enum CaptureError {
    #[error("target window is no longer available")]
    WindowNotFound,
    #[error("capture failed: {0}")]
    Backend(String),
    #[error("jpeg encoding failed: {0}")]
    Encode(String),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureTarget {
    pub id: isize,
    pub title: String,
    pub is_full_screen: bool,
}
#[derive(Debug, Clone)]
pub struct CapturedFrame {
    pub width: u16,
    pub height: u16,
    pub rgb: Vec<u8>,
}

pub fn encode_jpeg(frame: &CapturedFrame, quality: u8) -> Result<Vec<u8>, CaptureError> {
    let mut out = Vec::with_capacity((frame.width as usize * frame.height as usize) / 4);
    Encoder::new(&mut out, quality.clamp(10, 95))
        .encode(&frame.rgb, frame.width, frame.height, ColorType::Rgb)
        .map_err(|e| CaptureError::Encode(e.to_string()))?;
    Ok(out)
}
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
pub fn capture_frame(t: &CaptureTarget) -> Result<CapturedFrame, CaptureError> {
    #[cfg(target_os = "windows")]
    {
        windows_impl::capture_frame(t)
    }
    #[cfg(target_os = "android")]
    {
        android_impl::capture_frame(t)
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "android")))]
    {
        fallback_impl::capture_frame(t)
    }
}
pub fn inject_input(t: &CaptureTarget, e: &RemoteInputEvent) -> Result<(), CaptureError> {
    #[cfg(target_os = "windows")]
    {
        windows_impl::inject_input(t, e)
    }
    #[cfg(target_os = "android")]
    {
        android_impl::inject_input(t, e)
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "android")))]
    {
        fallback_impl::inject_input(t, e)
    }
}
#[cfg(target_os = "android")]
pub fn android_set_frame(w: u16, h: u16, rgb: Vec<u8>) {
    android_impl::set_frame(w, h, rgb);
}
#[cfg(target_os = "android")]
pub fn android_set_vm(ptr: usize) {
    android_impl::set_android_vm(ptr);
}

#[cfg(target_os = "android")]
pub fn android_cache_accessibility_class(env: &mut jni::JNIEnv) {
    android_impl::cache_accessibility_class(env);
}
