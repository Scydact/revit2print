#!/usr/bin/env bash
# Cross-compile the Windows CLI from Fedora (the desktop app is built on Windows: see
# rust/desktop and .github/workflows/release.yml).
# One-time setup:
#   sudo dnf install mingw64-gcc mingw64-winpthreads-static
#   rustup target add x86_64-pc-windows-gnu
set -euo pipefail
cd "$(dirname "$0")"
cargo build --release --target x86_64-pc-windows-gnu -p r2p-cli
out=dist/windows
mkdir -p "$out"
cp target/x86_64-pc-windows-gnu/release/revit2print.exe "$out/"
ls -la "$out"
