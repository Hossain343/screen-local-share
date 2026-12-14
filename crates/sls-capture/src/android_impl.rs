use crate::{CaptureError, CaptureTarget, CapturedFrame};
use sls_protocol::RemoteInputEvent;
use std::sync::{OnceLock, RwLock};
use tracing::debug;

static LATEST_FRAME: OnceLock<RwLock<Option<CapturedFrame>>> = OnceLock::new();

fn frame_slot() -> &'static RwLock<Option<CapturedFrame>> {
    LATEST_FRAME.get_or_init(|| RwLock::new(None))
}

/// Called by the Android JNI bridge after MediaProjection supplies a frame.
pub fn set_frame(width: u16, height: u16, rgb: Vec<u8>) {
    if width == 0 || height == 0 {
        return;
    }

    let expected = width as usize * height as usize * 3;
    if rgb.len() != expected {
        debug!(
            width,
            height,
            actual_bytes = rgb.len(),
            expected_bytes = expected,
            "Ignoring malformed Android screen frame"
        );
        return;
    }

    if let Ok(mut slot) = frame_slot().write() {
        *slot = Some(CapturedFrame { width, height, rgb });
    }
}

pub fn list_capture_targets() -> Vec<CaptureTarget> {
    vec![CaptureTarget {
        id: 0,
        title: "Android Screen (MediaProjection)".to_string(),
        is_full_screen: true,
    }]
}

pub fn capture_frame(_target: &CaptureTarget) -> Result<CapturedFrame, CaptureError> {
    frame_slot()
        .read()
        .map_err(|_| CaptureError::Backend("Android frame lock is unavailable".to_string()))?
        .clone()
        .ok_or_else(|| {
            CaptureError::Backend(
                "Waiting for Android screen-capture permission and the first frame".to_string(),
            )
        })
}

/// Android does not permit arbitrary remote touch injection for ordinary apps.
/// This remains a safe no-op; screen viewing works without Accessibility access.
pub fn inject_input(_target: &CaptureTarget, event: &RemoteInputEvent) -> Result<(), CaptureError> {
    debug!(
        ?event,
        "Remote input received; Android touch injection is not enabled"
    );
    Ok(())
}
