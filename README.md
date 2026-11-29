# Screen Local Share

High-performance, ultra-low-latency **Local Window/Screen Sharing & Remote Input Control** written in **Rust** for LAN environments (zero mandatory cloud relay).

## Key Features

- **Role Selection at Startup & Switchable in UI:**
  - **Sender (ارسال‌کننده):** Captures a specific Windows application window (via `PrintWindow` / `BitBlt`) or the full primary screen, generates a **4-digit pairing code**, streams frames over UDP, and injects incoming remote input directly into the target window's client rectangle.
  - **Receiver (دریافت‌کننده):** Connects via 4-digit code (with automatic LAN UDP broadcast discovery or direct manual IP/port fallback), renders live video with latest-frame-wins buffering, and sends full interactive input (clicks, taps, drags, scrolling, text input).
- **Multi-Client Fan-Out:** A single Sender captures & encodes once per frame and fans out MTU-safe UDP video datagrams to multiple simultaneous Receiver clients concurrently without blocking.
- **Cancelable Auto-Reconnect:** On entering Receiver mode, the app automatically attempts to reconnect to the last successful session (`settings.json`), shows explicit handshake status, and lets the user **cancel immediately** to enter a new 4-digit code / IP or pick another LAN host.
- **Mobile Orientation Toggle:** Explicit **Portrait / Landscape (عمودی / افقی)** toggle in the Receiver UI, wired to Android `Activity.setRequestedOrientation` (JNI) and iOS `UIWindowScene.requestGeometryUpdate` (C-ABI).
- **Full Settings Screen:** Inspect and modify manual Sender IP, TCP control port (`45820`), UDP video port (`45821`), UDP broadcast discovery port (`45822`), discovery toggle, handshake timeout, target FPS, JPEG quality, bitrate cap, max clients, and pairing policy (`Require4DigitCode` / `OpenLan`).

## Workspace Structure

```text
.
├── Cargo.toml                        # Rust workspace manifest
├── crates/
│   ├── sls-protocol/                 # Binary wire protocol, UDP chunking/reassembly, settings
│   ├── sls-capture/                  # Windows HWND capture + SendInput injection (with cross-platform fallback)
│   ├── sls-net/                      # Async Tokio multi-client Sender, Receiver, LAN discovery
│   ├── sls-ui/                       # Cross-platform egui/eframe UI (Sender, Receiver, Settings)
│   ├── sls-desktop/                  # Desktop binary (Windows Sender + Receiver)
│   └── sls-mobile/                   # Mobile library (Android cdylib + iOS staticlib)
├── platforms/
│   ├── android/                      # Android Manifest & GameActivity Kotlin host
│   └── ios/                          # iOS C header, AppDelegate.swift & Info.plist
├── scripts/
│   ├── build-windows.ps1             # Windows release build script
│   ├── build-android.sh              # Android NDK build script
│   └── build-ios.sh                  # iOS device + simulator build script
└── .github/workflows/build.yml       # CI matrix for Windows, Android, and iOS
```

## Build Instructions

### 1. Windows (Sender + Receiver)

Prerequisites: Rust stable (`rustup`), Visual Studio C++ Build Tools.

```powershell
.\scripts\build-windows.ps1
```

Or manually:

```powershell
rustup target add x86_64-pc-windows-msvc
cargo build --release -p sls-desktop --target x86_64-pc-windows-msvc
```

### 2. Android (Receiver / Client)

Prerequisites: Rust stable, Android NDK (`ANDROID_NDK_HOME` set), `cargo-ndk`.

```bash
chmod +x scripts/build-android.sh
./scripts/build-android.sh
```

This outputs `libsls_mobile.so` into `platforms/android/app/src/main/jniLibs/{arm64-v8a,armeabi-v7a,x86_64}/` ready to package with the Android host in `platforms/android/`.

### 3. iOS / iPhone (Receiver / Client)

Prerequisites: macOS with Xcode and Rust stable.

```bash
chmod +x scripts/build-ios.sh
./scripts/build-ios.sh
```

Link `target/aarch64-apple-ios/release/libsls_mobile.a` (or simulator library) with the Swift host in `platforms/ios/` (`AppDelegate.swift`, `sls_mobile.h`, `Info.plist`).
