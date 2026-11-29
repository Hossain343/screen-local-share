#!/usr/bin/env bash
set -euo pipefail

echo "==> Adding iOS Rust targets..."
rustup target add aarch64-apple-ios aarch64-apple-ios-sim

echo "==> Building iOS device static library (aarch64-apple-ios)..."
cargo build --release -p sls-mobile --target aarch64-apple-ios

echo "==> Building iOS simulator static library (aarch64-apple-ios-sim)..."
cargo build --release -p sls-mobile --target aarch64-apple-ios-sim

echo "==> iOS static libraries ready:"
echo "    Device:    target/aarch64-apple-ios/release/libsls_mobile.a"
echo "    Simulator: target/aarch64-apple-ios-sim/release/libsls_mobile.a"
