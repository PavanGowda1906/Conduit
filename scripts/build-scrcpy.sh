#!/usr/bin/env bash
# Builds a scrcpy 5.0.1 client with runtime display-rotation signals (SIGUSR1/SIGUSR2)
# and stages it, plus the matching server jar, under macos/.build/scrcpy/.
#
# A second patch fixes camera + microphone recordings on phones whose camera stamps frames
# with CLOCK_BOOTTIME (timestampSource REALTIME) while audio uses CLOCK_MONOTONIC: without it
# the video track starts hours into the file (the phone's total deep-sleep time).
#
# A third patch raises the adb-reverse listen backlog from 1 to 3. macOS refuses a loopback
# connection once the backlog is full, so a session with video, audio and control (three
# sockets) failed with "Server connection failed" whenever adb connected them faster than
# scrcpy accepted them.
#
# scripts/run-macos.sh copies both into Conduit.app/Contents/Resources so the camera
# preview can rotate in place instead of closing and reopening the scrcpy window.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="$ROOT/macos/.build/scrcpy"
SRC="$ROOT/macos/.build/scrcpy-src"
PATCHES=(
  "$ROOT/scripts/scrcpy-runtime-rotation.patch"
  "$ROOT/scripts/scrcpy-camera-record-clock.patch"
  "$ROOT/scripts/scrcpy-tunnel-backlog.patch"
)
VERSION="v5.0.1"

warn() { echo "warning: $*" >&2; }

if ! command -v meson >/dev/null 2>&1 || ! command -v ninja >/dev/null 2>&1 \
   || ! command -v pkg-config >/dev/null 2>&1; then
  warn "meson, ninja and pkg-config are required for runtime camera rotation; using Homebrew scrcpy"
  exit 0
fi
if ! command -v brew >/dev/null 2>&1; then
  warn "Homebrew is required for scrcpy build dependencies; using Homebrew scrcpy"
  exit 0
fi

BREW_PREFIX="$(brew --prefix)"
unset PKG_CONFIG_PATH
PKG_CONFIG_PATH="$BREW_PREFIX/lib/pkgconfig:$BREW_PREFIX/opt/ffmpeg/lib/pkgconfig:$BREW_PREFIX/opt/sdl3/lib/pkgconfig:$BREW_PREFIX/opt/libusb/lib/pkgconfig"
export PKG_CONFIG_PATH

if [ ! -d "$SRC/.git" ] || [ "$(git -C "$SRC" describe --tags --always 2>/dev/null || true)" != "$VERSION" ]; then
  echo "== scrcpy source $VERSION"
  rm -rf "$SRC"
  git clone --quiet --depth 1 --branch "$VERSION" https://github.com/Genymobile/scrcpy.git "$SRC"
fi

git -C "$SRC" checkout -- .
for PATCH in "${PATCHES[@]}"; do
  if ! git -C "$SRC" apply "$PATCH"; then
    echo "error: could not apply $PATCH" >&2
    exit 1
  fi
done

echo "== scrcpy runtime-rotation client"
rm -rf "$SRC/build-conduit"
LOG="$(mktemp -t conduit-scrcpy-build)"
trap 'rm -f "$LOG"' EXIT
if ! meson setup "$SRC/build-conduit" "$SRC" -Dbuildtype=release >"$LOG" 2>&1; then
  tail -40 "$LOG" >&2
  exit 1
fi
if ! ninja -C "$SRC/build-conduit" app/scrcpy >>"$LOG" 2>&1; then
  tail -40 "$LOG" >&2
  exit 1
fi

SERVER=""
for candidate in \
  "$(brew --prefix scrcpy 2>/dev/null || true)/share/scrcpy/scrcpy-server" \
  "$BREW_PREFIX/share/scrcpy/scrcpy-server" \
  "/usr/local/share/scrcpy/scrcpy-server" \
  "/opt/local/share/scrcpy/scrcpy-server"; do
  if [ -n "$candidate" ] && [ -f "$candidate" ]; then
    SERVER="$candidate"
    break
  fi
done

if [ -z "$SERVER" ]; then
  warn "scrcpy-server jar not found; using Homebrew scrcpy"
  rm -rf "$OUT"
  exit 0
fi

mkdir -p "$OUT"
cp "$SRC/build-conduit/app/scrcpy" "$OUT/scrcpy-conduit"
chmod +x "$OUT/scrcpy-conduit"
cp "$SERVER" "$OUT/scrcpy-server"
# Window icons: the client has no install prefix, so Conduit points SCRCPY_ICON_DIR at these.
mkdir -p "$OUT/scrcpy-icons"
cp "$SRC/app/data/scrcpy.png" "$SRC/app/data/disconnected.png" "$OUT/scrcpy-icons/"
echo "Staged $OUT/scrcpy-conduit"
