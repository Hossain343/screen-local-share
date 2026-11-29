use crate::{CaptureError, CaptureTarget, CapturedFrame};
use sls_protocol::RemoteInputEvent;
use std::sync::atomic::{AtomicU32, Ordering};
use tracing::debug;

static FRAME_TICK: AtomicU32 = AtomicU32::new(0);

pub fn list_capture_targets() -> Vec<CaptureTarget> {
    vec![CaptureTarget {
        id: 0,
        title: "Virtual Test Display (Non-Windows Preview)".to_string(),
        is_full_screen: true,
    }]
}

pub fn capture_frame(_target: &CaptureTarget) -> Result<CapturedFrame, CaptureError> {
    let width: u16 = 640;
    let height: u16 = 360;
    let tick = FRAME_TICK.fetch_add(1, Ordering::Relaxed);
    let mut rgb = vec![0u8; (width as usize) * (height as usize) * 3];

    for y in 0..height as usize {
        for x in 0..width as usize {
            let idx = (y * width as usize + x) * 3;
            rgb[idx] = ((x as u32 + tick * 2) % 256) as u8;
            rgb[idx + 1] = ((y as u32 + tick) % 256) as u8;
            rgb[idx + 2] = 96;
        }
    }

    Ok(CapturedFrame { width, height, rgb })
}

pub fn inject_input(_target: &CaptureTarget, event: &RemoteInputEvent) -> Result<(), CaptureError> {
    debug!(?event, "Remote input received (non-Windows fallback)");
    Ok(())
}
