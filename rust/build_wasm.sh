#!/usr/bin/env bash
# Build both WASM variants into web/pkg-st (stable, single thread) and
# web/pkg-mt (nightly, threads via wasm-bindgen-rayon; needs COOP/COEP).
set -euo pipefail
cd "$(dirname "$0")"
cargo build --release -p r2p-wasm --target wasm32-unknown-unknown
wasm-bindgen --target web --out-dir web/pkg-st target/wasm32-unknown-unknown/release/r2p_wasm.wasm

RUSTFLAGS='-C target-feature=+atomics,+bulk-memory,+mutable-globals
 -C link-arg=--shared-memory -C link-arg=--import-memory -C link-arg=--max-memory=4294967296
 -C link-arg=--export=__wasm_init_tls -C link-arg=--export=__tls_size
 -C link-arg=--export=__tls_align -C link-arg=--export=__tls_base' \
cargo +nightly build --release -p r2p-wasm --features threads --target wasm32-unknown-unknown \
  -Z build-std=panic_abort,std --target-dir target/mt
wasm-bindgen --target web --out-dir web/pkg-mt target/mt/wasm32-unknown-unknown/release/r2p_wasm.wasm
# printer list for the page's picker (same table as the Rust core)
cp core/src/printers.json web/printers.json
ls -la web/pkg-st/*.wasm web/pkg-mt/*.wasm
