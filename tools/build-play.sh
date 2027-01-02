#!/bin/sh
# Build the interactive client separately from the headless battle workers.
set -eu
cd "$(dirname "$0")/.."
target="${CARGO_TARGET_DIR:-target}"
out="$target/play"
cargo rustc --locked -p rera21-engine-core --lib --crate-type cdylib --release \
    --target wasm32-unknown-unknown -- -C link-arg=-zstack-size=8388608
wasm-bindgen --target web --no-typescript --out-name client --out-dir "$out" \
    "$target/wasm32-unknown-unknown/release/rera21_engine_core.wasm"
cp apps/web/index.html apps/web/style.css apps/web/site.webmanifest "$out/"
cp crates/engine-core/branding/RERA21.png "$out/brand.png"
cp crates/engine-core/branding/Icon.png "$out/app-icon.png"
for file in apps/web/*.mjs; do
    case "$file" in *.test.mjs) continue ;; esac
    cp "$file" "$out/"
done
printf 'Serve %s on localhost or over HTTPS. Supply your own game files.\n' "$out"
