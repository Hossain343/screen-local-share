# Build Screen Local Share (Sender + Receiver) for Windows x86_64
$ErrorActionPreference = "Stop"

Write-Host "==> Checking Rust toolchain..."
rustup target add x86_64-pc-windows-msvc

Write-Host "==> Running protocol unit tests..."
cargo test -p sls-protocol

Write-Host "==> Building Windows release binary (sls-desktop)..."
cargo build --release -p sls-desktop --target x86_64-pc-windows-msvc

Write-Host "==> Build complete: target\x86_64-pc-windows-msvc\release\screen-local-share.exe"
