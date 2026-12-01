#!/bin/sh
# Build the preview package: the same eros-math kernel compiled to wasm32, with JS glue from the
# pinned wasm-bindgen CLI (0.2.130, must equal the crate version; see solana/TOOLCHAIN.md).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here/../.."
cargo build -p eros-math-wasm --target wasm32-unknown-unknown --release
test "$(wasm-bindgen --version)" = "wasm-bindgen 0.2.130" || { echo "need wasm-bindgen-cli 0.2.130"; exit 1; }
wasm-bindgen --target web --out-dir "$here/pkg" target/wasm32-unknown-unknown/release/eros_math_wasm.wasm
