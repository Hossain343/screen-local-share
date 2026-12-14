use sls_protocol::Orientation;
use sls_ui::{OrientationCallback, ScreenLocalShareApp};
use std::sync::{Arc, OnceLock};

/// Optional C callback registered by the iOS Swift/ObjC host to rotate the
/// device screen when the user taps the Portrait / Landscape toggle.
pub type IosOrientationFn = extern "C" fn(is_landscape: i32);

static IOS_ORIENTATION_CB: OnceLock<IosOrientationFn> = OnceLock::new();

/// Called from iOS `AppDelegate.swift` to register the native orientation handler.
#[no_mangle]
pub extern "C" fn sls_register_ios_orientation_callback(cb: IosOrientationFn) {
    let _ = IOS_ORIENTATION_CB.set(cb);
}

/// Entry point invoked by the iOS host application.
#[no_mangle]
pub extern "C" fn sls_ios_main() {
    let _ = tracing_subscriber::fmt().try_init();

    let orient_cb: OrientationCallback = Arc::new(|orientation: Orientation| {
        if let Some(cb) = IOS_ORIENTATION_CB.get() {
            let flag = match orientation {
                Orientation::Portrait => 0,
                Orientation::Landscape => 1,
            };
            cb(flag);
        }
    });

    let options = eframe::NativeOptions::default();
    let _ = eframe::run_native(
        "Screen Local Share",
        options,
        Box::new(move |_cc| Ok(Box::new(ScreenLocalShareApp::new(Some(orient_cb))))),
    );
}

/// JNI callback called by MainActivity after the Android MediaProjection
/// service converts the current screen image to tightly packed RGB24.
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_io_screenlocalshare_MainActivity_nativeOnFrame(
    mut env: jni::JNIEnv,
    _class: jni::objects::JClass,
    data: jni::objects::JByteArray,
    width: jni::sys::jint,
    height: jni::sys::jint,
) {
    if width <= 0 || height <= 0 || width > 8192 || height > 8192 {
        return;
    }

    let Ok(rgb) = env.convert_byte_array(&data) else {
        return;
    };

    sls_capture::android_set_frame(width as u16, height as u16, rgb);
}

/// Android `GameActivity` entry point (`libsls_mobile.so`).
#[cfg(target_os = "android")]
#[no_mangle]
pub fn android_main(app: android_activity::AndroidApp) {
    let _ = tracing_subscriber::fmt().try_init();

    let vm_ptr = app.vm_as_ptr() as usize;
    let activity_ptr = app.activity_as_ptr() as usize;

    let orient_cb: OrientationCallback = Arc::new(move |orientation: Orientation| {
        let requested = match orientation {
            Orientation::Portrait => 1i32,
            Orientation::Landscape => 0i32,
        };
        unsafe {
            if let Ok(vm) = jni::JavaVM::from_raw(vm_ptr as *mut jni::sys::JavaVM) {
                if let Ok(mut env) = vm.attach_current_thread() {
                    let activity =
                        jni::objects::JObject::from_raw(activity_ptr as jni::sys::jobject);
                    let _ = env.call_method(
                        &activity,
                        "setRequestedOrientation",
                        "(I)V",
                        &[jni::objects::JValue::Int(requested)],
                    );
                    std::mem::forget(activity);
                }
            }
        }
    });

    use winit::platform::android::EventLoopBuilderExtAndroid;

    let mut options = eframe::NativeOptions::default();
    options.event_loop_builder = Some(Box::new(move |builder| {
        builder.with_android_app(app);
    }));

    let _ = eframe::run_native(
        "Screen Local Share",
        options,
        Box::new(move |_cc| Ok(Box::new(ScreenLocalShareApp::new(Some(orient_cb))))),
    );
}
