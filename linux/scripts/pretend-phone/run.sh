#!/usr/bin/env bash
# Tries the real app without a phone: the release build and a pretend phone (conduit-e2e's, with the real protocol),
# each in a network of its own with one cable between. Nothing here reaches another computer, a phone, the
# desktop or this user's settings.
#
#   linux/scripts/pretend-phone/run.sh [STEPS.py]      default: tour.py; exit code 0 when every step passed
#   linux/scripts/pretend-phone/run.sh linux/scripts/pretend-phone/guide.py    a new user's first start, with a pretend adb
#
# Pictures and logs land in linux/target/pretend-phone, or in PICTURES (emptied first): with one each, two can run
# side by side. Needs KWin, dbus-broker, python3-gobject, at-spi2-core,
# wl-clipboard and unprivileged user namespaces (a Fedora or Arch KDE system has them).
# BIN and PHONE name other builds than the ones in linux/target; RUST_LOG the app's log level.
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; repo="$(cd "$here/../../.." && pwd)"
BIN="${BIN:-$repo/linux/target/release/conduit}"; PHONE="${PHONE:-$repo/linux/target/debug/examples/pretend_phone}"
[ -x "$BIN" ] || { echo "no app: cargo build --release --manifest-path linux/Cargo.toml -p conduit-gtk" >&2; exit 2; }
[ -x "$PHONE" ] || { echo "no phone: cargo build --manifest-path linux/Cargo.toml -p conduit-e2e --example pretend_phone" >&2; exit 2; }
steps="$(realpath "${1:-$here/tour.py}")"; out="${PICTURES:-$repo/linux/target/pretend-phone}"; code=0
box="$(mktemp -d /tmp/pretend.XXXXXX)"; trap 'rm -rf -- "$box"' EXIT
rm -rf -- "$out"; mkdir -p "$out" "$box"/{home/Downloads,config,data,cache,state,runtime,bin}; chmod 700 "$box/runtime"
for s in adb scrcpy; do printf '#!/bin/sh\nexit 1\n' > "$box/bin/$s"; chmod 755 "$box/bin/$s"; done
cat > "$box/net.sh" <<'IN'
unshare -n sleep 300 & ns=$!
for i in $(seq 40); do [ "$(readlink /proc/$ns/ns/net)" != "$(readlink /proc/self/ns/net)" ] && break; sleep 0.05; done
ip link set lo up; ip link add app0 type veth peer name phone0 || exit 1
ip link set phone0 netns $ns
ip addr add 10.55.0.1/24 dev app0; ip link set app0 up
P="nsenter -t $ns -n"; $P ip link set lo up; $P ip addr add 10.55.0.2/24 dev phone0; $P ip link set phone0 up
mkfifo "$BOX/orders"; exec 9<>"$BOX/orders"
$P "$PHONE" "$XDG_CONFIG_HOME/conduit" "$XDG_DATA_HOME/conduit" 10.55.0.2 <&9 >"$OUT/phone.log" 2>&1 & ph=$!
for i in $(seq 40); do grep -q ready "$OUT/phone.log" && break; sleep 0.1; done
unshare -U --map-user=1000 --map-group=1000 bash "$BOX/desk.sh"; code=$?
echo quit >&9; kill $ph $ns 2>/dev/null; wait 2>/dev/null
exit $code
IN
cat > "$box/desk.sh" <<'IN'
export DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/bus"
systemd-socket-activate -E XDG_RUNTIME_DIR -E DBUS_SESSION_BUS_ADDRESS -E DBUS_STARTER_ADDRESS="$DBUS_SESSION_BUS_ADDRESS" -l "$XDG_RUNTIME_DIR/bus" dbus-broker-launch --scope user >"$OUT/bus.log" 2>&1 & d=$!
for i in $(seq 40); do busctl --user list >/dev/null 2>&1 && break; sleep 0.1; done
export AT_SPI_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/a11y"
systemd-socket-activate -E XDG_RUNTIME_DIR -E DBUS_SESSION_BUS_ADDRESS="$AT_SPI_BUS_ADDRESS" -l "$XDG_RUNTIME_DIR/a11y" dbus-broker-launch --scope user >"$OUT/a11y.log" 2>&1 & a=$!
for i in $(seq 40); do busctl --address="$AT_SPI_BUS_ADDRESS" list >/dev/null 2>&1 && break; sleep 0.1; done
/usr/libexec/at-spi2-registryd >>"$OUT/a11y.log" 2>&1 & g=$!
KWIN_SCREENSHOT_NO_PERMISSION_CHECKS=1 KWIN_WAYLAND_NO_PERMISSION_CHECKS=1 kwin_wayland --virtual --width 1440 --height 900 --socket wayland-pp --no-lockscreen --no-global-shortcuts --no-kactivities >"$OUT/kwin.log" 2>&1 & k=$!
for i in $(seq 50); do [ -S "$XDG_RUNTIME_DIR/wayland-pp" ] && break; sleep 0.1; done
export WAYLAND_DISPLAY=wayland-pp GDK_BACKEND=wayland
python3 "$STEPS" 2>&1; code=$?
kill $k $g $a $d 2>/dev/null; wait 2>/dev/null
exit $code
IN
env -i PATH="$box/bin:/usr/bin:/bin:/usr/sbin:/sbin" HOME="$box/home" XDG_CONFIG_HOME="$box/config" XDG_DATA_HOME="$box/data" XDG_CACHE_HOME="$box/cache" \
  XDG_STATE_HOME="$box/state" XDG_RUNTIME_DIR="$box/runtime" LANG=C.UTF-8 BOX="$box" OUT="$out" PYTHONPATH="$here" PYTHONDONTWRITEBYTECODE=1 BIN="$BIN" PHONE="$PHONE" STEPS="$steps" \
  CONDUIT_ADB="$box/bin/adb" CONDUIT_FONT_DIR="$repo/macos/Conduit/Resources/Fonts:$repo/linux/conduit-gtk/data/fonts" GDK_DEBUG=no-portals ADW_DISABLE_PORTAL=1 GSK_RENDERER=cairo RUST_LOG="${RUST_LOG:-info}" \
  timeout -k 5 "${LIMIT:-260}" unshare -Urnm bash "$box/net.sh" || code=$?
grep -hE 'WARN|ERROR|CRITICAL|panick' "$out/app.log" | cut -c8-240 | sort | uniq -c | sort -rn | head -12
exit "$code"
