#!/usr/bin/env bash
# Builds the WebAssembly module and generates JS bindings:
#   web/pkg/          ES module for browsers (used by web/ferroedit.js)
#   target/pkg-node/  CommonJS module for Node tests
#   web/pkg-ts*/      the TypeScript service's modules, for web/rust-ts.worker.js
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build -p ferroedit-wasm -p ferroedit-ts-wasm -p ferroedit-ts-wasm-syntax --target wasm32-unknown-unknown --release
WASM=target/wasm32-unknown-unknown/release/ferroedit_wasm.wasm

wasm-bindgen --target web --out-dir web/pkg "$WASM"
wasm-bindgen --target nodejs --out-dir target/pkg-node "$WASM"
TS=target/wasm32-unknown-unknown/release
wasm-bindgen --target web --out-dir web/pkg-ts "$TS/ferroedit_ts_wasm.wasm"
wasm-bindgen --target web --out-dir web/pkg-ts-syntax "$TS/ferroedit_ts_wasm_syntax.wasm"
echo "built: web/pkg, web/pkg-ts, web/pkg-ts-syntax and target/pkg-node"
