#!/usr/bin/env bash
# Builds libconduit_ffi.a and generates the UniFFI Swift bindings for macos/.
#   (default)  universal release library (aarch64 + x86_64)
#   --dev      host architecture only, debug profile, for fast local iteration
set -euo pipefail

DEV=0
for arg in "$@"; do
  case "$arg" in
    --dev) DEV=1 ;;
    -h|--help) sed -n '2,4p' "$0"; exit 0 ;;
    *) echo "unknown option: $arg" >&2; exit 2 ;;
  esac
done

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
command -v cargo >/dev/null || { echo "cargo not found; install Rust via https://rustup.rs" >&2; exit 1; }

export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-13.0}"
if [ "$DEV" = 1 ]; then
  case "$(uname -m)" in
    arm64) TARGETS=(aarch64-apple-darwin) ;;
    x86_64) TARGETS=(x86_64-apple-darwin) ;;
    *) echo "unsupported host architecture $(uname -m)" >&2; exit 1 ;;
  esac
  PROFILE=debug
else
  TARGETS=(aarch64-apple-darwin x86_64-apple-darwin)
  PROFILE=release
fi

cd "$ROOT"
for t in "${TARGETS[@]}"; do
  rustup target list --installed | grep -qx "$t" || rustup target add "$t"
  if [ "$PROFILE" = release ]; then
    cargo build -p conduit-ffi --release --target "$t"
  else
    cargo build -p conduit-ffi --target "$t"
  fi
done

LIBS="$ROOT/macos/Libs"
GEN_SWIFT="$ROOT/macos/Conduit/Generated"
GEN_C="$ROOT/macos/ConduitFFI"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
mkdir -p "$LIBS" "$GEN_SWIFT" "$GEN_C"

INPUTS=()
for t in "${TARGETS[@]}"; do INPUTS+=("target/$t/$PROFILE/libconduit_ffi.a"); done
lipo -create "${INPUTS[@]}" -output "$LIBS/libconduit_ffi.a"

# Bindings are generated from the compiled library so they match the exported scaffolding.
cargo run -q -p conduit-ffi --features bindgen --bin uniffi-bindgen -- generate \
  --library "target/${TARGETS[0]}/$PROFILE/libconduit_ffi.dylib" \
  --language swift --out-dir "$TMP"

cp "$TMP/conduit_ffi.swift" "$GEN_SWIFT/conduit_ffi.swift"
cp "$TMP/conduit_ffiFFI.h" "$GEN_C/conduit_ffiFFI.h"
cp "$TMP/conduit_ffiFFI.modulemap" "$GEN_C/module.modulemap"

echo "OK: $LIBS/libconduit_ffi.a"
lipo -info "$LIBS/libconduit_ffi.a"
