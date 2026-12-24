#!/usr/bin/env bash
# Design screenshots: builds conduit, runs it on a private GTK Broadway display and writes PNGs
# of the design gallery and of every app section (light and dark) into an output directory.
#
# Usage: bash linux/scripts/design-shots.sh [--out DIR] [--gallery-only|--app-only] [--release]
#                                           [--scale 1|2] [--schemes light,dark] [--glass MODE]
#   --out DIR        output directory (default: linux/target/design-shots)
#   --gallery-only   only the design gallery (conduit --design-gallery)
#   --app-only       only the app sections
#   --release        optimized build
#   --scale 2        render at 2x
#   --schemes LIST   comma list of light, dark (default both)
#   --glass MODE     glass mode for the run: on (default; the material renders on the headless
#                    display), reduced, off or auto
#   --wallpaper PATH backdrop image for the run (default: none, the procedural Lens scene)
#
# CONDUIT_UI=mac shows the new look (1280x820, 716x822 and 1536x864); CONDUIT_SNAPSHOT_PAGES=home,settings
# and CONDUIT_SNAPSHOT_SIZES=1280x820 limit a run.
#
# Isolation: the app runs in a throwaway HOME / XDG dirs (no pairing, no saved settings), on a
# private D-Bus session (dbus-run-session) and a private Broadway display whose HTTP server
# listens on a unix socket only. `adb` and `scrcpy` are stubs that exit 1, so nothing here
# talks to a phone or the network. Snapshots are rendered inside the app
# (CONDUIT_SNAPSHOT_DIR, design/snapshot.rs); the real screen is never captured.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
MANIFEST="$ROOT/linux/Cargo.toml"
out="$ROOT/linux/target/design-shots"
profile=debug
scale=1
schemes="light,dark"
run_gallery=1
run_app=1
glass=on
wallpaper=none

while (($#)); do
    case "$1" in
        --out) out="${2:?--out needs a directory}"; shift ;;
        --gallery-only) run_app=0 ;;
        --app-only) run_gallery=0 ;;
        --release) profile=release ;;
        --scale) scale="${2:?--scale needs 1 or 2}"; shift ;;
        --schemes) schemes="${2:?--schemes needs a list}"; shift ;;
        --glass) glass="${2:?--glass needs a mode}"; shift ;;
        --wallpaper) wallpaper="${2:?--wallpaper needs a path}"; shift ;;
        -h|--help) sed -n '2,22p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
    shift
done

for tool in cargo dbus-run-session; do
    command -v "$tool" >/dev/null 2>&1 || { echo "$tool not found" >&2; exit 1; }
done
broadwayd="$(command -v gtk4-broadwayd || true)"
if [[ -z "$broadwayd" ]]; then
    echo "gtk4-broadwayd not found (Arch: part of gtk4; Debian/Ubuntu: libgtk-4-bin)" >&2
    exit 1
fi

case "$scale" in 1|2) ;; *) echo "--scale must be 1 or 2" >&2; exit 2 ;; esac
mkdir -p "$out"
out="$(cd "$out" && pwd)"

build_args=(build --manifest-path "$MANIFEST" -p conduit-gtk)
[[ "$profile" == release ]] && build_args+=(--release)
# CONDUIT_MIRROR_CLIPS=DIR (1080x2400.h264, 2400x1080.h264): the Mirror page in every state instead,
# with the engine's fake phone playing the clips.
if [[ -n "${CONDUIT_MIRROR_CLIPS:-}" ]]; then build_args+=(--features demo); run_gallery=0; fi
cargo "${build_args[@]}"
bin="$ROOT/linux/target/$profile/conduit"

sandbox="$(mktemp -d "${TMPDIR:-/tmp}/conduit-shots.XXXXXX")"
broadway_pid=""
cleanup() {
    [[ -n "$broadway_pid" ]] && kill "$broadway_pid" 2>/dev/null || true
    rm -rf -- "$sandbox"
}
trap cleanup EXIT

mkdir -p "$sandbox"/{home,config,data,cache,state,runtime,bin}
chmod 700 "$sandbox/runtime"
for stub in adb scrcpy; do
    printf '#!/bin/sh\nexit 1\n' >"$sandbox/bin/$stub"
    chmod 755 "$sandbox/bin/$stub"
done

# A session bus with no service directories: nothing (portals, document FUSE mounts, keyrings)
# can be auto-started inside the run.
cat >"$sandbox/session.conf" <<EOF
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir=$sandbox/runtime</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
EOF

display=":7"
XDG_RUNTIME_DIR="$sandbox/runtime" "$broadwayd" --unixsocket "$sandbox/runtime/broadway-http" "$display" \
    >"$sandbox/broadwayd.log" 2>&1 &
broadway_pid=$!
for _ in $(seq 50); do
    [[ -S "$sandbox/runtime/broadway8.socket" ]] && break
    sleep 0.1
done
if [[ ! -S "$sandbox/runtime/broadway8.socket" ]]; then
    echo "broadwayd did not start:" >&2
    cat "$sandbox/broadwayd.log" >&2
    exit 1
fi

# Google Sans Flex / Code live in the Linux data dir, the shared fonts in the macOS resources.
font_dir="$ROOT/linux/conduit-gtk/data/fonts:$ROOT/macos/Conduit/Resources/Fonts"
case "$glass" in auto|on|reduced|off) ;; *) echo "--glass must be auto, on, reduced or off" >&2; exit 2 ;; esac
if [[ "$wallpaper" != none ]]; then
    [[ -f "$wallpaper" ]] || { echo "--wallpaper: not a file: $wallpaper" >&2; exit 2; }
    wallpaper="$(cd "$(dirname "$wallpaper")" && pwd)/$(basename "$wallpaper")"
fi

run() {
    env -i \
        PATH="$sandbox/bin:/usr/bin:/bin" \
        HOME="$sandbox/home" \
        XDG_CONFIG_HOME="$sandbox/config" \
        XDG_DATA_HOME="$sandbox/data" \
        XDG_CACHE_HOME="$sandbox/cache" \
        XDG_STATE_HOME="$sandbox/state" \
        XDG_RUNTIME_DIR="$sandbox/runtime" \
        LANG="${LANG:-C.UTF-8}" \
        GDK_BACKEND=broadway \
        BROADWAY_DISPLAY="$display" \
        GTK_A11Y=none \
        ${CONDUIT_UI_FONT:+CONDUIT_UI_FONT="$CONDUIT_UI_FONT"} \
        ${CONDUIT_DEMO_CALL:+CONDUIT_DEMO_CALL="$CONDUIT_DEMO_CALL"} \
        ${CONDUIT_MIRROR_CLIPS:+CONDUIT_MIRROR_CLIPS="$CONDUIT_MIRROR_CLIPS"} \
        ${CONDUIT_DEMO_CAPTURES:+CONDUIT_DEMO_CAPTURES="$CONDUIT_DEMO_CAPTURES"} \
        ${CONDUIT_MIRROR_ONLY:+CONDUIT_MIRROR_ONLY="$CONDUIT_MIRROR_ONLY"} \
        ${CONDUIT_UI:+CONDUIT_UI="$CONDUIT_UI"} \
        ${CONDUIT_SNAPSHOT_PAGES:+CONDUIT_SNAPSHOT_PAGES="$CONDUIT_SNAPSHOT_PAGES"} \
        ${CONDUIT_SNAPSHOT_SIZES:+CONDUIT_SNAPSHOT_SIZES="$CONDUIT_SNAPSHOT_SIZES"} \
        GSK_RENDERER=cairo \
        CONDUIT_ADB="$sandbox/bin/adb" \
        CONDUIT_FONT_DIR="$font_dir" \
        CONDUIT_GLASS_MODE="$glass" \
        CONDUIT_WALLPAPER="$wallpaper" \
        CONDUIT_DEMO=1 \
        CONDUIT_SNAPSHOT_DIR="$out" \
        CONDUIT_SNAPSHOT_SCALE="$scale" \
        CONDUIT_SNAPSHOT_SCHEMES="$schemes" \
        RUST_LOG="${RUST_LOG:-warn,conduit::design=info}" \
        GDK_DEBUG=no-portals \
        ADW_DISABLE_PORTAL=1 \
        timeout 560 dbus-run-session --config-file="$sandbox/session.conf" -- "$bin" "$@"
}

status=0
if ((run_gallery)); then
    echo "gallery..."
    run --design-gallery || status=$?
fi
if ((run_app)); then
    echo "app sections..."
    run || status=$?
fi

shopt -s nullglob
shots=("$out"/*.png)
if ((${#shots[@]} == 0)); then
    echo "no screenshots were written (exit $status)" >&2
    exit 1
fi
printf '%s\n' "${shots[@]}"
exit "$status"
