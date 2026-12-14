# Android 13+ screen capture patch

Patch base: `8dc37d68697c9d3645a86d5b0133b4006489ff76`

## Intended Android support

- Minimum Android version: Android 13 / API 33.
- Compile SDK: 35.
- Target SDK: 35.
- Designed to use Android's public MediaProjection API, rather than Samsung-private APIs.
- One UI 8 / 9 compatibility still needs real-device testing; this patch does not claim certification.

## What changed

- Adds an Android capture backend that stores the latest RGB24 frame for the existing Rust JPEG/UDP sender.
- Adds a Kotlin MediaProjection foreground service.
- Requests the Android screen-capture consent dialog from the visible activity.
- Declares the MediaProjection foreground-service type and required permissions.
- Removes the forced portrait orientation so the Android display can rotate.
- Leaves Windows and iOS source paths untouched.

## Apply

Copy the files in this ZIP into the repository root, preserving their folder paths. These are replacement files unless marked new:

- New: `crates/sls-capture/src/android_impl.rs`
- New: `platforms/android/app/src/main/java/io/screenlocalshare/ScreenCaptureService.kt`
- New: `ANDROID_TESTING.md`
- Replace: `crates/sls-capture/src/lib.rs`
- Replace: `crates/sls-mobile/src/lib.rs`
- Replace: `crates/sls-mobile/Cargo.toml`
- Replace: `platforms/android/app/src/main/java/io/screenlocalshare/MainActivity.kt`
- Replace: `platforms/android/app/src/main/AndroidManifest.xml`
- Replace: `platforms/android/app/build.gradle`

## Build

From the repository root, build the Rust Android library first:

```bash
./scripts/build-android.sh
```

Then build the Android app from `platforms/android`:

```bash
./gradlew :app:assembleDebug
```

Install the debug APK and accept Android's screen-sharing prompt. After granting permission, choose **Sender** on the phone and start a session. Connect to it from the desktop Receiver on the same LAN.

## Important current limitation

Android does not let a normal app inject arbitrary remote touch events into other apps. This patch enables Android screen capture as a Sender; it does not add an Accessibility Service for remote touch control. Receiver mode and Windows-side input injection are not changed.

## Test checklist

1. Android 13/API 33: install, grant screen capture, start Sender, connect from desktop.
2. Android 14/API 34: repeat and confirm the foreground-service notification remains visible.
3. Android 15/API 35: repeat after rotating the device.
4. One UI 8 and One UI 9: repeat on actual Samsung devices, including screen lock/unlock and app background/foreground.
5. Deny the screen-capture prompt: Receiver mode should still open; Sender will report that it is waiting for permission/frames.
