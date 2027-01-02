#!/bin/sh
# Starts the AppImage on this system and checks that it stays up, and that the tools inside it run.
# For throwaway containers: needs Xvfb and dbus-run-session, no phone, no FUSE.
#
#   sh linux/packaging/appimage/smoke.sh <file.AppImage>
set -eu

app="$(readlink -f "$1")"
dir="$(mktemp -d)"
trap 'rm -rf "$dir"' EXIT
here="$(cd "$(dirname "$0")" && pwd)"
cd "$dir"

echo "== $(. /etc/os-release && echo "$PRETTY_NAME")"
"$app" --appimage-extract >/dev/null
root=""
for d in squashfs-root AppDir; do
    if [ -e "$d/AppRun" ]; then root="$dir/$d"; break; fi
done
[ -n "$root" ] || { echo "nothing was extracted" >&2; exit 1; }
"$root/bin/adb" --version | head -n 1
scrcpy="$("$root/bin/scrcpy" --version | head -n 1 | cut -d' ' -f2)"
echo "scrcpy $scrcpy"
# Mirror inside the app works with checked releases only; Arch may ship a newer one any day.
# Conduit's own server file (share/conduit) then does the mirror.
grep '^const SUPPORTED' "$here/../../crates/conduit-mirror/src/install.rs" | grep -qF "\"$scrcpy\"" ||
    ls "$root"/share/conduit/scrcpy-server-* >/dev/null 2>&1 ||
    { echo "scrcpy $scrcpy is not in SUPPORTED (conduit-mirror/src/install.rs): check it and add it" >&2; exit 1; }
# The one-click install of a new phone (build.sh says where it is).
{ [ -f "$root/share/conduit/Conduit-Companion.apk" ] && grep -q '^CONDUIT_PHONE_APP=' "$root/.env"; } ||
    { echo "the phone app is missing" >&2; exit 1; }
[ -f "$root/share/scrcpy/scrcpy-server" ] || { echo "scrcpy-server is missing" >&2; exit 1; }

mkdir -m 700 run home
Xvfb :87 -screen 0 1280x900x24 >/dev/null 2>&1 &
xvfb=$!
sleep 2
code=0
env -u WAYLAND_DISPLAY DISPLAY=:87 HOME="$dir/home" XDG_RUNTIME_DIR="$dir/run" APPIMAGE_EXTRACT_AND_RUN=1 RUST_LOG=info \
    timeout 25 dbus-run-session -- "$app" >log 2>&1 || code=$?
kill "$xvfb" 2>/dev/null || true
cat log
# Still running when the time was up: 124, or 143 with BusyBox.
[ "$code" = 124 ] || [ "$code" = 143 ] || { echo "Conduit ended by itself with $code" >&2; exit 1; }
# Logged while the window is made. Nothing is paired here, so there is no connection to wait for.
grep -q "design fonts: 5 bundled" log || { echo "Conduit did not get as far as its window" >&2; exit 1; }
if grep -qi "panicked" log; then exit 1; fi
echo "OK"
