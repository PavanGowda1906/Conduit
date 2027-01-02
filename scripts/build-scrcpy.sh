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
# A fourth patch (scrcpy-screen-power.patch, applied after rotation) turns the phone's panel
# off / on during a running mirror by signal (SIGTTIN / SIGTTOU), sent as scrcpy's own
# SET_DISPLAY_POWER message: the phone stays unlocked and the mirror keeps streaming, where
# `cmd display power-off 0` stops display 0's composition on Android 16. The app checks the
# client binary for the patch's log string before sending either signal.
#
# A fifth patch (scrcpy-double-click.patch) logs one line for a double click on the picture, so
# the app can switch the phone's panel where vivo's launcher would lock the phone.
#
# A sixth patch (scrcpy-session-server.patch) gives every session its own server file on the phone.
# Picture and sound start together as two sessions; with the shared scrcpy-server.jar one deleted
# the file while the other was still loading it, and that one failed with "Server connection failed".
#
# A seventh patch (scrcpy-picture-delay.patch) logs once a second how late pictures arrive, when the app
# asks for it, so the Mirror can take a lighter picture while the link cannot keep up.
#
# An eighth patch (scrcpy-game-mode.patch) gives a running window a mouse that acts as if plugged into the
# phone, and takes it back, so Game Mode in PC Mode does not close the apps on its display.
#
# A ninth patch (scrcpy-true-mouse.patch) sends the mouse to Conduit's helper on the phone, so that dragging
# selects text instead of scrolling. The helper is the Linux app's (linux/crates/conduit-mirror/helper).
#
# A tenth patch (scrcpy-record-start.patch) creates the recording file before the streams start: scrcpy
# crashed when a stream was faster than the thread that created the file.
#
# An eleventh patch (scrcpy-home-click.patch) keeps the second of two quick clicks on the phone's home screen
# from the phone, where many launchers lock it as soon as that lands, and wakes a sleeping phone with a click.
#
# A twelfth patch (scrcpy-hand-over.patch) tells the app about ⌘V and drops instead of handling them itself.
#
# A thirteenth patch (scrcpy-trackpad.patch) makes a page follow two fingers on a trackpad: as wheel notches it went
# several times as far, in big steps.
#
# Supply chain (F-30): the source is pinned to a commit, checked after every clone and on
# reuse, and the scrcpy-server jar must match a pinned SHA-256 (the upstream release asset for
# the same version). A Homebrew jar is used only when its hash matches; otherwise the release
# asset is downloaded and verified. Nothing unverified is staged: a hash or commit mismatch
# fails the build, and any other failure removes macos/.build/scrcpy so the app falls back to
# Homebrew scrcpy instead of bundling a stale helper.
#
# scripts/run-macos.sh copies both into Conduit.app/Contents/Resources so the camera
# preview can rotate in place instead of closing and reopening the scrcpy window.
#
# --standalone (release.yml): a client that needs nothing but macOS itself. scrcpy's own scripts build
# SDL, FFmpeg (LGPL), dav1d and libusb from sources with pinned SHA-256 sums and link them statically.
# Needs wget, cmake, nasm, autoconf, automake and libtool too. Every failure is an error then.
set -euo pipefail

STANDALONE=""
case "${1:-}" in
  "") ;;
  --standalone) STANDALONE=1 ;;
  *) echo "usage: $0 [--standalone]" >&2; exit 2 ;;
esac

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="$ROOT/macos/.build/scrcpy"
SRC="$ROOT/macos/.build/scrcpy-src"
PATCHES=(
  "$ROOT/scripts/scrcpy-runtime-rotation.patch"
  "$ROOT/scripts/scrcpy-screen-power.patch"
  "$ROOT/scripts/scrcpy-camera-record-clock.patch"
  "$ROOT/scripts/scrcpy-tunnel-backlog.patch"
  "$ROOT/scripts/scrcpy-double-click.patch"
  "$ROOT/scripts/scrcpy-session-server.patch"
  "$ROOT/scripts/scrcpy-picture-delay.patch"
  "$ROOT/scripts/scrcpy-game-mode.patch"
  "$ROOT/scripts/scrcpy-true-mouse.patch"
  "$ROOT/scripts/scrcpy-record-start.patch"
  "$ROOT/scripts/scrcpy-home-click.patch"
  "$ROOT/scripts/scrcpy-hand-over.patch"
  "$ROOT/scripts/scrcpy-trackpad.patch"
)
# Label only; the commit below is what is built. Peeled commit of the annotated tag, from
# `git ls-remote https://github.com/Genymobile/scrcpy 'refs/tags/v5.0.1^{}'`.
VERSION="v5.0.1"
COMMIT="a60891aea193d92e7e5c3942700eca63f9d19a5f"
# scrcpy-server-v5.0.1 release asset (733930 bytes); matches the digest GitHub lists for it.
SERVER_URL="https://github.com/Genymobile/scrcpy/releases/download/$VERSION/scrcpy-server-$VERSION"
SERVER_SHA256="764eb6f79811d5211fe9df341120882ba9994c7a61b897d7bf3fb662e53bc536"

warn() { echo "warning: $*" >&2; }
# Not built: drop any earlier staged helper so run-macos.sh cannot bundle a stale one.
fallback() { [ -z "$STANDALONE" ] || die "$*"; warn "$*; using Homebrew scrcpy"; rm -rf "$OUT"; exit 0; }
# Verification failure: never fall back silently.
die() { echo "error: $*" >&2; rm -rf "$OUT"; exit 1; }

sha256_of() { shasum -a 256 "$1" | awk '{print $1}'; }

if ! command -v meson >/dev/null 2>&1 || ! command -v ninja >/dev/null 2>&1 \
   || ! command -v pkg-config >/dev/null 2>&1; then
  fallback "meson, ninja and pkg-config are required for runtime camera rotation"
fi
if ! command -v brew >/dev/null 2>&1; then
  fallback "Homebrew is required for scrcpy build dependencies"
fi

BREW_PREFIX="$(brew --prefix)"
unset PKG_CONFIG_PATH
[ -n "$STANDALONE" ] || PKG_CONFIG_PATH="$BREW_PREFIX/lib/pkgconfig:$BREW_PREFIX/opt/ffmpeg/lib/pkgconfig:$BREW_PREFIX/opt/sdl3/lib/pkgconfig:$BREW_PREFIX/opt/libusb/lib/pkgconfig"
[ -n "$STANDALONE" ] || export PKG_CONFIG_PATH

if [ ! -d "$SRC/.git" ] || [ "$(git -C "$SRC" rev-parse HEAD 2>/dev/null || true)" != "$COMMIT" ]; then
  echo "== scrcpy source $VERSION ($COMMIT)"
  rm -rf "$SRC"
  git -c advice.detachedHead=false clone --quiet --depth 1 --branch "$VERSION" https://github.com/Genymobile/scrcpy.git "$SRC" \
    || fallback "could not clone scrcpy $VERSION"
  HEAD_COMMIT="$(git -C "$SRC" rev-parse HEAD)"
  if [ "$HEAD_COMMIT" != "$COMMIT" ]; then
    rm -rf "$SRC"
    die "scrcpy tag $VERSION points at $HEAD_COMMIT, expected $COMMIT (tag moved?)"
  fi
fi

git -C "$SRC" checkout --quiet -- .
git -C "$SRC" clean --quiet -fd -- app/src   # files the patches add
for PATCH in "${PATCHES[@]}"; do
  git -C "$SRC" apply "$PATCH" || die "could not apply $PATCH"
done

echo "== scrcpy runtime-rotation client"
rm -rf "$SRC/build-conduit"
LOG="$(mktemp -t conduit-scrcpy-build)"
DL=""
trap 'rm -f "$LOG"; [ -z "$DL" ] || rm -rf "$DL"' EXIT
OPTIONS=(-Dbuildtype=release)
if [ -n "$STANDALONE" ]; then
  for dep in sdl dav1d ffmpeg libusb; do
    echo "== $dep"
    if ! bash "$SRC/app/deps/$dep.sh" macos native static >"$LOG" 2>&1; then
      tail -60 "$LOG" >&2
      die "could not build $dep"
    fi
  done
  DEPS="$SRC/app/deps/work/install/macos-native-static"
  # Never what the system or Homebrew has.
  export PKG_CONFIG_LIBDIR="$DEPS/lib/pkgconfig"
  OPTIONS+=(-Dstatic=true -Dcompile_server=false -Db_lto=true --strip "-Dc_args=-I$DEPS/include" "-Dc_link_args=-L$DEPS/lib")
fi
if ! meson setup "$SRC/build-conduit" "$SRC" "${OPTIONS[@]}" >"$LOG" 2>&1; then
  tail -40 "$LOG" >&2
  die "meson setup failed"
fi
if ! ninja -C "$SRC/build-conduit" app/scrcpy >>"$LOG" 2>&1; then
  tail -40 "$LOG" >&2
  die "ninja build failed"
fi

# Server jar: a Homebrew copy only when it is byte-identical to the pinned release asset.
SERVER=""
for candidate in \
  "$(brew --prefix scrcpy 2>/dev/null || true)/share/scrcpy/scrcpy-server" \
  "$BREW_PREFIX/share/scrcpy/scrcpy-server" \
  "/usr/local/share/scrcpy/scrcpy-server" \
  "/opt/local/share/scrcpy/scrcpy-server"; do
  [ -f "$candidate" ] || continue
  if [ "$(sha256_of "$candidate")" = "$SERVER_SHA256" ]; then
    SERVER="$candidate"
    break
  fi
  warn "ignoring $candidate: not the $VERSION server (SHA-256 mismatch)"
done

if [ -z "$SERVER" ]; then
  echo "== scrcpy-server $VERSION (release asset)"
  DL="$(mktemp -d -t conduit-scrcpy-server)"
  if ! curl -fsSL --proto '=https' --max-time 120 -o "$DL/scrcpy-server" "$SERVER_URL"; then
    fallback "could not download scrcpy-server $VERSION"
  fi
  GOT="$(sha256_of "$DL/scrcpy-server")"
  [ "$GOT" = "$SERVER_SHA256" ] \
    || die "downloaded scrcpy-server has SHA-256 $GOT, expected $SERVER_SHA256; refusing to bundle it"
  SERVER="$DL/scrcpy-server"
fi

if [ -n "$STANDALONE" ]; then
  OTHERS="$(otool -L "$SRC/build-conduit/app/scrcpy" | tail -n +2 | awk '{print $1}' | grep -v -E '^(/usr/lib|/System/Library)/' || true)"
  [ -z "$OTHERS" ] || die "the client needs libraries that are not part of macOS: $OTHERS"
fi

rm -rf "$OUT"
mkdir -p "$OUT"
cp "$SRC/build-conduit/app/scrcpy" "$OUT/scrcpy-conduit"
chmod +x "$OUT/scrcpy-conduit"
cp "$SERVER" "$OUT/scrcpy-server"
[ "$(sha256_of "$OUT/scrcpy-server")" = "$SERVER_SHA256" ] || die "staged scrcpy-server does not match the pinned SHA-256"
# Window icons: the client has no install prefix, so Conduit points SCRCPY_ICON_DIR at these.
mkdir -p "$OUT/scrcpy-icons"
cp "$SRC/app/data/scrcpy.png" "$SRC/app/data/disconnected.png" "$OUT/scrcpy-icons/"
if [ -n "$STANDALONE" ]; then
  LICENSES="$OUT/scrcpy-licenses"
  mkdir -p "$LICENSES"
  cp "$SRC/LICENSE" "$LICENSES/scrcpy.txt"
  cp "$SRC"/app/deps/work/sources/sdl-*/LICENSE.txt "$LICENSES/SDL.txt"
  cp "$SRC"/app/deps/work/sources/ffmpeg-*/COPYING.LGPLv2.1 "$LICENSES/FFmpeg.txt"
  cp "$SRC"/app/deps/work/sources/dav1d-*/COPYING "$LICENSES/dav1d.txt"
  cp "$SRC"/app/deps/work/sources/libusb-*/COPYING "$LICENSES/libusb.txt"
  cat >"$LICENSES/README.txt" <<TEXT
scrcpy-conduit is scrcpy $VERSION (https://github.com/Genymobile/scrcpy, commit $COMMIT), changed by
Conduit. The changes are scripts/scrcpy-*.patch in Conduit's source, and scripts/build-scrcpy.sh
--standalone builds the program from them, with SDL, FFmpeg, dav1d and libusb linked in. Which versions
of those, and where their sources come from: app/deps/*.sh in scrcpy's source.
scrcpy-server is the file scrcpy publishes for that version, unchanged.
TEXT
fi
echo "Staged $OUT/scrcpy-conduit (scrcpy $VERSION $COMMIT, server SHA-256 verified)"
