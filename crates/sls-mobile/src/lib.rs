use sls_protocol::Orientation;
use sls_ui::{OrientationCallback, ScreenLocalShareApp};
use std::sync::{Arc, OnceLock};

pub type IosOrientationFn = extern "C" fn(is_landscape: i32);
static IOS_ORIENTATION_CB: OnceLock<IosOrientationFn> = OnceLock::new();

#[no_mangle]
pub extern "C" fn sls_register_ios_orientation_callback(cb: IosOrientationFn) {
    let _ = IOS_ORIENTATION_CB.set(cb);
}
#[no_mangle]
pub extern "C" fn sls_ios_main() {
    let _ = tracing_subscriber::fmt().try_init();
    let callback: OrientationCallback = Arc::new(|orientation| {
        if let Some(cb) = IOS_ORIENTATION_CB.get() {
            cb(if orientation == Orientation::Landscape {
                1
            } else {
                0
            });
        }
    });
    let _ = eframe::run_native(
        "Screen Local Share",
        eframe::NativeOptions::default(),
        Box::new(move |_cc| Ok(Box::new(ScreenLocalShareApp::new(Some(callback))))),
    );
}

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
    // This callback originates from MainActivity, so FindClass uses the app's
    // class loader. Cache a global class reference for later Rust worker threads.
    sls_capture::android_cache_accessibility_class(&mut env);
    if let Ok(rgb) = env.convert_byte_array(&data) {
        sls_capture::android_set_frame(width as u16, height as u16, rgb);
    }
}

#[cfg(target_os = "android")]
#[no_mangle]
pub fn android_main(app: android_activity::AndroidApp) {
    let _ = tracing_subscriber::fmt().try_init();
    let vm_ptr = app.vm_as_ptr() as usize;
    sls_capture::android_set_vm(vm_ptr);
    let activity_ptr = app.activity_as_ptr() as usize;
    let callback: OrientationCallback = Arc::new(move |orientation| {
        let requested = if orientation == Orientation::Portrait {
            1i32
        } else {
            0i32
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
        Box::new(move |_cc| Ok(Box::new(ScreenLocalShareApp::new(Some(callback))))),
    );
}
