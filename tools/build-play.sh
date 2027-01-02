#!/bin/sh
# The embedded host needs only stable Rust. The website stages both variants.
set -eu
cd "$(dirname "$0")/.."
case "$*" in
    ""|--threads) ;;
    *) echo "Usage: $0 [--threads]" >&2; exit 2 ;;
esac
target="${CARGO_TARGET_DIR:-target}"
mkdir -p "$target"
tmp=$(mktemp -d "$target/.rera21-play.XXXXXX")
cleanup() {
    if [ -d "$tmp/previous" ] && [ ! -e "$target/play" ]; then
        mv "$tmp/previous" "$target/play" || return
    fi
    rm -rf "$tmp"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
out="$tmp/new"
cargo rustc --locked -p rera21-engine-core --lib --crate-type cdylib --release \
    --target wasm32-unknown-unknown -- -C link-arg=-zstack-size=8388608
wasm-bindgen --target web --no-typescript --out-name client --out-dir "$out" \
    "$target/wasm32-unknown-unknown/release/rera21_engine_core.wasm"
cp apps/web/index.html apps/web/style.css apps/web/site.webmanifest "$out/"
cp crates/engine-core/branding/RERA21.png "$out/brand.png"
cp crates/engine-core/branding/Icon.png "$out/app-icon.png"
for file in apps/web/*.mjs; do
    case "$file" in *.test.mjs|*/pool.mjs) continue ;; esac
    cp "$file" "$out/"
done
if [ "${1:-}" = "--threads" ]; then
    . ./tools/wasm-threads.sh
    # The pinned early 1.100 nightly predates allocator_api stabilization.
    # Use zerocopy's pre-stabilization path, as on the stable serial build.
    export RUSTFLAGS="$RUSTFLAGS --cfg no_zerocopy_allocator_api_1_100_0"
    build="$target/web-build"
    cargo +"${RERA21_NIGHTLY:-nightly}" rustc -Z build-std=std,panic_abort --locked --release \
        --target-dir "$build" -p rera21-engine-core --lib --crate-type cdylib \
        --target wasm32-unknown-unknown --features web-threads -- -C link-arg=-zstack-size=8388608
    wasm-bindgen --target web --no-typescript --out-name threaded --out-dir "$build/bindings" \
        "$build/wasm32-unknown-unknown/release/rera21_engine_core.wasm"
    cp apps/web/pool.mjs "$out/"
    node tools/bind-play.mjs "$build/bindings" "$out"
fi
if [ -e "$target/play" ]; then mv "$target/play" "$tmp/previous"; fi
mv "$out" "$target/play"
printf 'Serve %s on localhost or over HTTPS. Supply your own game files.\n' "$target/play"
