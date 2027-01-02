#!/bin/sh
# Usage: tools/check.sh [stage...]
# Without arguments, run the stable toolchain stages. A failed stage does not stop the later ones,
# so a formatting or lint error cannot hide a test result. The exit status is
# nonzero if any stage failed. CI runs the same stages in separate jobs.
set -eu
cd "$(dirname "$0")/.."
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"

run_stage() {
  case "$1" in
    format)
      cargo fmt --all -- --check
      ;;
    lint)
      cargo clippy --locked --offline --workspace --all-targets -- -D warnings
      ;;
    lint-wasm)
      cargo clippy --locked --offline --workspace --lib --target wasm32-unknown-unknown -- -D warnings
      ;;
    lint-preview)
      # Compiles the optional GPU preview. This needs no display or GPU.
      cargo clippy --locked --offline -p rera21-render-wgpu --features preview --all-targets -- -D warnings
      ;;
    test)
      cargo test --locked --offline --workspace --no-fail-fast
      ;;
    test-release)
      cargo test --locked --offline --release --no-fail-fast -p rera21-sim -p rera21-client -p rera21-assets -p rera21-render-api -p rera21-profiles
      ;;
    bench)
      cargo bench --locked --offline -p rera21-sim --bench spatial
      ;;
    compare-probe)
      cargo build --locked --offline -p rera21-probe --bin rera21-probe
      cargo build --locked --offline -p rera21-probe --lib --target wasm32-unknown-unknown
      node tools/wasm.mjs
      ;;
    compare-match)
      cargo build --locked --offline -p rera21-match --bin rera21-match
      cargo build --locked --offline -p rera21-match --lib --target wasm32-unknown-unknown
      node tools/platform.mjs
      ;;
    compare-parallel)
      cargo build --release --locked -p rera21-match --example parallel-replay --features parallel-diagnostics
      ./tools/build-web.sh --features parallel-diagnostics
      if [ "${RERA21_CHECK_PLAY:-0}" = 1 ]; then
        node tools/parallel.mjs --interactive
      else
        node tools/parallel.mjs
      fi
      ;;
    render-preview)
      # Real GPU validation. Missing hardware must not look like a successful render.
      cargo run --locked --offline -p rera21-render-wgpu --features preview --example world
      ;;
    *)
      echo "unknown stage: $1" >&2
      return 2
      ;;
  esac
}

if [ $# -eq 0 ]; then
  set -- format lint lint-wasm lint-preview test test-release bench compare-probe compare-match
  if [ "${RERA21_PREVIEW:-0}" = 1 ]; then
    set -- "$@" render-preview
  fi
fi

failed=
for stage in "$@"; do
  echo "== $stage"
  # The subshell keeps `set -e` active inside the stage. It must not be part of an
  # `if` or `||`, because the shell ignores `set -e` there.
  set +e
  (set -e; run_stage "$stage")
  status=$?
  set -e
  if [ "$status" -ne 0 ]; then
    failed="$failed $stage"
  fi
done

if [ -n "$failed" ]; then
  echo "error: failed stages:$failed" >&2
  exit 1
fi
echo "PASS: $*"
