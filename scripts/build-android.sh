#!/usr/bin/env bash
set -euo pipefail

echo "==> Adding Android Rust targets..."
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android

if ! command -v cargo-ndk >/dev/null 2>&1; then
  echo "==> Installing cargo-ndk..."
  cargo install cargo-ndk
fi

echo "==> Building Android native libraries (libsls_mobile.so)..."
cargo ndk \
  -t arm64-v8a \
  -t armeabi-v7a \
  -t x86_64 \
  -o platforms/android/app/src/main/jniLibs \
  build --release -p sls-mobile

echo "==> Android native libraries built in platforms/android/app/src/main/jniLibs"
