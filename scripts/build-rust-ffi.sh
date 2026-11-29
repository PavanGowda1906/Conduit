#!/usr/bin/env bash
# Builds libconduit_ffi.a (universal) and generates the UniFFI Swift bindings for macos/.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
command -v cargo >/dev/null || { echo "cargo not found; install Rust via https://rustup.rs" >&2; exit 1; }

export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-13.0}"
TARGETS=(aarch64-apple-darwin x86_64-apple-darwin)
PROFILE=release

cd "$ROOT"
for t in "${TARGETS[@]}"; do
  rustup target list --installed | grep -qx "$t" || rustup target add "$t"
  cargo build -p conduit-ffi --$PROFILE --target "$t"
done

LIBS="$ROOT/macos/Libs"
GEN_SWIFT="$ROOT/macos/Conduit/Generated"
GEN_C="$ROOT/macos/ConduitFFI"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
mkdir -p "$LIBS" "$GEN_SWIFT" "$GEN_C"

lipo -create \
  "target/aarch64-apple-darwin/$PROFILE/libconduit_ffi.a" \
  "target/x86_64-apple-darwin/$PROFILE/libconduit_ffi.a" \
  -output "$LIBS/libconduit_ffi.a"

# Bindings are generated from the compiled library so they match the exported scaffolding.
cargo run -q -p conduit-ffi --bin uniffi-bindgen -- generate \
  --library "target/aarch64-apple-darwin/$PROFILE/libconduit_ffi.dylib" \
  --language swift --out-dir "$TMP"

cp "$TMP/conduit_ffi.swift" "$GEN_SWIFT/conduit_ffi.swift"
cp "$TMP/conduit_ffiFFI.h" "$GEN_C/conduit_ffiFFI.h"
cp "$TMP/conduit_ffiFFI.modulemap" "$GEN_C/module.modulemap"

echo "OK: $LIBS/libconduit_ffi.a"
lipo -info "$LIBS/libconduit_ffi.a"
