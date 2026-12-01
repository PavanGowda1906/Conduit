#!/usr/bin/env bash
# Rebuilds the Rust FFI and the macOS app, then relaunches the menu-bar app.
# Use after any Rust or Swift change; `open` alone keeps running the old binary.
#   scripts/run-macos.sh            debug FFI + Debug app (fast iteration)
#   scripts/run-macos.sh --release  universal release FFI + Release app
# Regenerates macos/Conduit.xcodeproj when xcodegen is installed, so new Swift
# files are picked up automatically.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

CONFIG=Debug
FFI_ARGS=(--dev)
if [ "${1:-}" = "--release" ]; then
  CONFIG=Release
  FFI_ARGS=()
elif [ -n "${1:-}" ]; then
  echo "usage: $0 [--release]" >&2
  exit 2
fi

if command -v xcodegen >/dev/null 2>&1; then
  echo "== xcodegen"
  (cd macos && xcodegen generate --quiet)
fi

echo "== Rust FFI"
bash scripts/build-rust-ffi.sh "${FFI_ARGS[@]}"

echo "== scrcpy runtime rotation"
bash scripts/build-scrcpy.sh

echo "== macOS app ($CONFIG)"
LOG="$(mktemp -t conduit-xcodebuild)"
trap 'rm -f "$LOG"' EXIT
if ! xcodebuild -project macos/Conduit.xcodeproj -scheme Conduit -configuration "$CONFIG" \
  -derivedDataPath macos/.build build CODE_SIGNING_ALLOWED=NO >"$LOG" 2>&1; then
  tail -40 "$LOG" >&2
  exit 1
fi

APP="$ROOT/macos/.build/Build/Products/$CONFIG/Conduit.app"
if [ ! -d "$APP" ]; then
  echo "build did not produce $APP" >&2
  exit 1
fi

# The runtime-rotation client is staged outside the app so a missing build falls
# back to Homebrew scrcpy (which relaunches on rotation) instead of shipping a
# half-configured bundle.
if [ -x "$ROOT/macos/.build/scrcpy/scrcpy-conduit" ] \
   && [ -f "$ROOT/macos/.build/scrcpy/scrcpy-server" ]; then
  mkdir -p "$APP/Contents/Resources"
  cp "$ROOT/macos/.build/scrcpy/scrcpy-conduit" "$APP/Contents/Resources/scrcpy-conduit"
  cp "$ROOT/macos/.build/scrcpy/scrcpy-server" "$APP/Contents/Resources/scrcpy-server"
  chmod +x "$APP/Contents/Resources/scrcpy-conduit"
else
  rm -f "$APP/Contents/Resources/scrcpy-conduit" "$APP/Contents/Resources/scrcpy-server"
fi

# A running LSUIElement app keeps its old binary; quit it before opening the new one.
osascript -e 'if application id "com.conduit.mac" is running then tell application id "com.conduit.mac" to quit' \
  >/dev/null 2>&1 || true
for _ in $(seq 1 30); do
  pgrep -f "Conduit.app/Contents/MacOS/Conduit" >/dev/null 2>&1 || break
  sleep 0.1
done

open "$APP"
echo "Launched $APP"
echo "Conduit is a menu-bar app: use its icon in the macOS menu bar."
