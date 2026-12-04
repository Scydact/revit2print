#!/usr/bin/env bash
# Build both WASM variants into web/public/pkg-st (stable, single thread) and
# web/public/pkg-mt (nightly, threads via wasm-bindgen-rayon; needs COOP/COEP).
set -euo pipefail
cd "$(dirname "$0")"
cargo build --release -p r2p-wasm --target wasm32-unknown-unknown
wasm-bindgen --target web --out-dir web/public/pkg-st target/wasm32-unknown-unknown/release/r2p_wasm.wasm

RUSTFLAGS='-C target-feature=+atomics,+bulk-memory,+mutable-globals
 -C link-arg=--shared-memory -C link-arg=--import-memory -C link-arg=--max-memory=4294967296
 -C link-arg=--export=__wasm_init_tls -C link-arg=--export=__tls_size
 -C link-arg=--export=__tls_align -C link-arg=--export=__tls_base' \
cargo +nightly build --release -p r2p-wasm --features threads --target wasm32-unknown-unknown \
  -Z build-std=panic_abort,std --target-dir target/mt
wasm-bindgen --target web --out-dir web/public/pkg-mt target/mt/wasm32-unknown-unknown/release/r2p_wasm.wasm
# wasm-bindgen-rayon 1.3 starts each thread with the old init(module, memory) call, which
# newer wasm-bindgen warns about once per thread: pass the object form instead
sed -i 's/pkg\.default(data\.module, data\.memory)/pkg.default({ module_or_path: data.module, memory: data.memory })/' \
  web/public/pkg-mt/snippets/wasm-bindgen-rayon-*/src/workerHelpers*.js
grep -q 'module_or_path: data.module' web/public/pkg-mt/snippets/wasm-bindgen-rayon-*/src/workerHelpers.no-bundler.js
# printer list for the page's picker (same table as the Rust core)
cp core/src/printers.json web/public/printers.json
ls -la web/public/pkg-st/*.wasm web/public/pkg-mt/*.wasm
