use crate::{CaptureError, CaptureTarget, CapturedFrame};
use jni::{
    objects::{GlobalRef, JClass, JValue},
    JNIEnv, JavaVM,
};
use sls_protocol::{MouseButton, RemoteInputEvent};
use std::sync::{OnceLock, RwLock};
use tracing::debug;

static LATEST_FRAME: OnceLock<RwLock<Option<CapturedFrame>>> = OnceLock::new();
static ANDROID_VM_PTR: OnceLock<usize> = OnceLock::new();
static ACCESSIBILITY_CLASS: OnceLock<GlobalRef> = OnceLock::new();

fn frame_slot() -> &'static RwLock<Option<CapturedFrame>> {
    LATEST_FRAME.get_or_init(|| RwLock::new(None))
}

pub fn set_android_vm(vm_ptr: usize) {
    let _ = ANDROID_VM_PTR.set(vm_ptr);
}

/// Cache the app class while running on a Java-originated JNI call.
/// FindClass on an arbitrary Rust-attached thread may use the wrong class loader.
pub fn cache_accessibility_class(env: &mut JNIEnv) {
    if ACCESSIBILITY_CLASS.get().is_some() {
        return;
    }

    let class = match env.find_class("io/screenlocalshare/RemoteInputAccessibilityService") {
        Ok(class) => class,
        Err(error) => {
            let _ = env.exception_clear();
            tracing::error!(
                ?error,
                "Could not find RemoteInputAccessibilityService from app class loader"
            );
            return;
        }
    };

    match env.new_global_ref(class) {
        Ok(global) => {
            let _ = ACCESSIBILITY_CLASS.set(global);
            tracing::info!("Cached RemoteInputAccessibilityService JNI class");
        }
        Err(error) => {
            let _ = env.exception_clear();
            tracing::error!(
                ?error,
                "Could not create global JNI reference for accessibility service"
            );
        }
    }
}

pub fn set_frame(width: u16, height: u16, rgb: Vec<u8>) {
    if width == 0 || height == 0 || rgb.len() != width as usize * height as usize * 3 {
        return;
    }
    if let Ok(mut slot) = frame_slot().write() {
        *slot = Some(CapturedFrame { width, height, rgb });
    }
}

pub fn list_capture_targets() -> Vec<CaptureTarget> {
    vec![CaptureTarget {
        id: 0,
        title: "Android Screen (MediaProjection)".into(),
        is_full_screen: true,
    }]
}

pub fn capture_frame(_: &CaptureTarget) -> Result<CapturedFrame, CaptureError> {
    frame_slot()
        .read()
        .map_err(|_| CaptureError::Backend("Android frame lock unavailable".into()))?
        .clone()
        .ok_or_else(|| {
            CaptureError::Backend("Waiting for screen-capture permission and first frame".into())
        })
}

fn call_accessibility(
    method: &str,
    signature: &str,
    args: &[JValue],
) -> Result<(), CaptureError> {
    let ptr = *ANDROID_VM_PTR
        .get()
        .ok_or_else(|| CaptureError::Backend("Android JNI is not initialized".into()))?;

    let vm = unsafe {
        JavaVM::from_raw(ptr as *mut jni::sys::JavaVM)
            .map_err(|e| CaptureError::Backend(e.to_string()))?
    };

    let mut env = vm
        .attach_current_thread()
        .map_err(|e| CaptureError::Backend(e.to_string()))?;

    let global_class = ACCESSIBILITY_CLASS
        .get()
        .ok_or_else(|| {
            CaptureError::Backend(
                "Accessibility class has not been cached yet".into()
            )
        })?;

    let class_obj = env
        .new_local_ref(global_class.as_obj())
        .map_err(|e| CaptureError::Backend(e.to_string()))?;

    let class = JClass::from(class_obj);

    env.call_static_method(class, method, signature, args)
        .map(|_| ())
        .map_err(|e| CaptureError::Other(format!("JNI call failed: {e}")))
}

pub fn inject_input(_: &CaptureTarget, event: &RemoteInputEvent) -> Result<(), CaptureError> {
    match event {
        RemoteInputEvent::PointerDown {
            x,
            y,
            button: MouseButton::Left,
        } => call_accessibility(
            "pointerDown",
            "(FF)V",
            &[JValue::Float(*x), JValue::Float(*y)],
        ),
        RemoteInputEvent::PointerMove { x, y } => call_accessibility(
            "pointerMove",
            "(FF)V",
            &[JValue::Float(*x), JValue::Float(*y)],
        ),
        RemoteInputEvent::PointerUp {
            x,
            y,
            button: MouseButton::Left,
        } => call_accessibility(
            "pointerUp",
            "(FF)V",
            &[JValue::Float(*x), JValue::Float(*y)],
        ),
        RemoteInputEvent::Scroll {
            x,
            y,
            delta_x,
            delta_y,
        } => call_accessibility(
            "scrollAt",
            "(FFFF)V",
            &[
                JValue::Float(*x),
                JValue::Float(*y),
                JValue::Float(*delta_x),
                JValue::Float(*delta_y),
            ],
        ),
        other => {
            debug!(
                ?other,
                "Android bridge currently supports pointer and scroll input"
            );
            Ok(())
        }
    }
}
