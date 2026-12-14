# Android touch control + latency patch

Based on `main` at commit `e6ff4f1d635ea57de9ef24b73701088f08f82ae4`.

## Changes
- Adds an optional Accessibility Service to inject pointer down/move/up and scroll gestures.
- The owner must manually enable it in Android Settings; it is not silently activated.
- It does not request permission to read window content.
- Uses `acquireLatestImage()`, a two-buffer ImageReader, and scales high-resolution capture to a maximum of 1280x720 before JNI transfer.

## Apply
Extract this ZIP at the repository root, preserving folder paths. Replace existing files with matching paths.

## Enable touch
On the Android Sender, open Settings > Accessibility > Installed/Downloaded apps > Screen Local Share Remote Input, enable it, and accept Android's confirmation. Menu wording varies by device. Disable the service again when remote touch is not needed.

## Build
From repository root: `./scripts/build-android.sh`
Then from `platforms/android`: `./gradlew :app:assembleDebug`

## Latency
The 1280x720 cap reduces CPU work, memory copying and JPEG payload size. Latest-frame capture avoids processing a backlog. Real latency still depends on Wi-Fi, thermal throttling, sender JPEG settings and receiver decoding. Test both devices on the same 5 GHz Wi-Fi network.

## Limitations
This is experimental and must be tested on the actual Samsung device and Android versions. Android may cancel gestures on secure system surfaces. Keyboard/text input is not included. Android TV support is not implied.
