#!/usr/bin/env bash
# Anywhere-link plan, Phase 2 spike (docs/design/2026-12-13-anywhere-link-plan.md): the one
# cable visit that sets up the no-adb mirror so it needs no tap on the phone after a reboot.
#
# Needs the phone on this Mac's USB with adb authorized. On the V2437 that means unplugging the
# USB-C Ethernet adapter, so a Mac that reaches the internet through the phone is offline while
# the cable is in. Nothing here touches the phone's Wi-Fi, mobile data, tethering or Airplane
# Mode, and nothing reboots it.
#
# Changes the phone only when asked:
#   check            read-only: app version, PROJECT_MEDIA and TURN_SCREEN_ON app-ops,
#                    "Nearby devices" (BLUETOOTH_ADVERTISE/CONNECT), Bluetooth on, WRITE_SECURE_SETTINGS,
#                    Conduit Input enabled (yes/no only; other apps' services are never printed),
#                    companion service running, battery-optimization exemption, standby bucket
#   install          adb install -r of the optimized APK (keeps data and pairing), then starts the
#                    companion again (an install stops it), then check
#   grant            appops set com.conduit.companion PROJECT_MEDIA allow and TURN_SCREEN_ON allow
#                    (wakes a sleeping phone for a mirror; Android 14+), read back
#   enable-input     adds Conduit Input to enabled_accessibility_services (keeps the others),
#                    read back; reported honestly when Android refuses it (CLAUDE.md rule 9)
#   revoke           appops set com.conduit.companion PROJECT_MEDIA and TURN_SCREEN_ON default, read back
#   grant-nearby     pm grant BLUETOOTH_ADVERTISE + BLUETOOTH_CONNECT (the BLE finder), read back;
#                    never turns Bluetooth on (that stays the user's switch)
#   exempt-battery   adds the companion to Android's battery-optimization exemptions (deviceidle
#                    whitelist, kept across restarts), read back. Only when `check` showed it was
#                    not exempt and you want it: vivo's own Settings > Battery > Background power
#                    consumption management may still need "Allow" for Conduit by hand
#   all              check first (the state before anything changes), then install + grant +
#                    enable-input, then check again
#
# Order for the morning: QUIT Conduit on the Mac first (with it running, a plug-in also starts
# the companion and re-arms adb over USB, which restarts adbd in the middle of this script), plug
# the phone in, run `all`, then open the new Conduit build with the cable still in, wait until it
# shows the phone on USB, and unplug.
#
# Every device command passes -s <serial>. The serial is CONDUIT_PHONE_SERIAL / ANDROID_SERIAL
# when set, otherwise the single USB Android device with `model:` whose `pm path` finds the
# companion; zero or several is an error (CLAUDE.md rule 2). Results go to
# scripts/probes/results/ (git-ignored): names and yes/no only, never other apps' data.
set -euo pipefail

PKG="com.conduit.companion"
SERVICE_SHORT="$PKG/.ConduitInputAccessibilityService"
SERVICE_LONG="$PKG/$PKG.ConduitInputAccessibilityService"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
APK="$ROOT/android/app/build/outputs/apk/optimized/app-optimized.apk"
OUT_DIR="$ROOT/scripts/probes/results"
STAMP="$(date +%Y-%m-%d-%H%M%S)"
OUT="$OUT_DIR/anywhere-spike-$STAMP.txt"

die() { echo "error: $*" >&2; exit 1; }

ADB=""
for c in ${CONDUIT_ADB:+"$CONDUIT_ADB"} /opt/homebrew/bin/adb /usr/local/bin/adb "$HOME/Library/Android/sdk/platform-tools/adb"; do
  if [ -x "$c" ]; then ADB="$c"; break; fi
done
[ -n "$ADB" ] || die "adb not found"

# Same rules as perf-baseline.sh `serial`.
serial() {
  local listed pinned="${CONDUIT_PHONE_SERIAL:-${ANDROID_SERIAL:-}}" s found=()
  listed="$("$ADB" devices -l | awk '$2 == "device" && / usb:/ && / model:/ && $1 !~ /:/ && $1 !~ /\._/ && $1 ~ /^[A-Za-z0-9._-]+$/ { print $1 }')"
  if [ -n "$pinned" ]; then
    grep -qxF -- "$pinned" <<<"$listed" || { echo "error: $pinned is not an attached USB Android device" >&2; return 1; }
    listed="$pinned"
  fi
  while IFS= read -r s; do
    [ -n "$s" ] || continue
    if "$ADB" -s "$s" shell pm path "$PKG" 2>/dev/null | grep -q '^package:'; then found+=("$s"); fi
  done <<<"$listed"
  case "${#found[@]}" in
    1) echo "${found[0]}" ;;
    0) echo "error: no USB Android device has $PKG installed (plug the phone in, or set CONDUIT_PHONE_SERIAL)" >&2; return 1 ;;
    *) echo "error: several USB phones have $PKG; set CONDUIT_PHONE_SERIAL" >&2; return 1 ;;
  esac
}

record() { printf '%s\t%s\n' "$1" "$2" | tee -a "$OUT"; }

sh_dev() { "$ADB" -s "$S" shell "$@"; }

project_media() { app_op PROJECT_MEDIA; }

app_op() {
  # "<OP>: allow" (per package) or "No operations." / "default".
  local v
  v="$(sh_dev appops get "$PKG" "$1" 2>/dev/null | tr -d '\r' | head -1)"
  case "$v" in
    *"allow"*) echo "allow" ;;
    *"ignore"*|*"deny"*) echo "denied" ;;
    *) echo "default" ;;
  esac
}

input_enabled() {
  local list
  list="$(sh_dev settings get secure enabled_accessibility_services 2>/dev/null | tr -d '\r')"
  case ":$list:" in
    *":$SERVICE_SHORT:"*|*":$SERVICE_LONG:"*) echo "yes" ;;
    *) echo "no" ;;
  esac
}

check() {
  local ver wss
  ver="$(sh_dev dumpsys package "$PKG" 2>/dev/null | tr -d '\r' | awk -F= '/versionName=/{print $2; exit}')"
  wss="$(sh_dev dumpsys package "$PKG" 2>/dev/null | tr -d '\r' | grep -c 'android.permission.WRITE_SECURE_SETTINGS: granted=true' || true)"
  record "app_version" "${ver:-unknown}"
  record "project_media" "$(project_media)"
  record "turn_screen_on" "$(app_op TURN_SCREEN_ON)"
  record "nearby_devices" "$(nearby)"
  record "bluetooth_on" "$(sh_dev settings get global bluetooth_on 2>/dev/null | tr -d '\r')"
  record "write_secure_settings" "$([ "${wss:-0}" -gt 0 ] && echo granted || echo missing)"
  record "conduit_input_enabled" "$(input_enabled)"
  record "sdk" "$(sh_dev getprop ro.build.version.sdk | tr -d '\r')"
  # Why the phone might stop Conduit in the background (the link dropped overnight 2026-12-13
  # with the phone still pingable and 27777 refused). Read-only.
  local svc idle bucket
  svc="$(sh_dev dumpsys activity services "$PKG" 2>/dev/null | tr -d '\r' | grep -c 'ServiceRecord.*CompanionService' || true)"
  idle="$(sh_dev dumpsys deviceidle whitelist 2>/dev/null | tr -d '\r' | grep -c ",$PKG," || true)"
  bucket="$(sh_dev am get-standby-bucket "$PKG" 2>/dev/null | tr -d '\r' | head -1)"
  record "companion_service_running" "$([ "${svc:-0}" -gt 0 ] && echo yes || echo no)"
  record "battery_optimization_exempt" "$([ "${idle:-0}" -gt 0 ] && echo yes || echo no)"
  record "standby_bucket" "${bucket:-unknown}"
  record "companion_pid_present" "$(sh_dev pidof "$PKG" >/dev/null 2>&1 && echo yes || echo no)"
  # Why the process last ended (crash, low memory, the OEM, a user stop): reason codes and
  # times only. `exit-info` exists on Android 11+; an unknown command just records nothing.
  sh_dev dumpsys activity exit-info "$PKG" 2>/dev/null | tr -d '\r' \
    | grep -E '^ +timestamp=|reason=' | sed -E 's/ (pss|rss|description|trace)=.*//' | head -6 \
    | while IFS= read -r line; do record "exit_info" "$(echo "$line" | sed -E 's/^ +//')"; done
}

install_apk() {
  [ -f "$APK" ] || die "no optimized APK at $APK (build: . scripts/android-env.sh && (cd android && ./gradlew :app:assembleOptimized))"
  echo "Installing over the existing app (keeps data and pairing; the companion restarts, so the link drops for a moment)..."
  "$ADB" -s "$S" install -r "$APK" | tail -1
  record "install" "done"
  # An install stops the app: start the companion the way the Mac does over USB.
  "$ADB" -s "$S" shell am start-foreground-service -n "$PKG/.CompanionService" >/dev/null 2>&1 || true
  sleep 2
  record "companion_restarted" "$(sh_dev pidof "$PKG" >/dev/null 2>&1 && echo yes || echo no)"
}

grant() {
  local op now
  for op in PROJECT_MEDIA TURN_SCREEN_ON; do
    sh_dev appops set "$PKG" "$op" allow
    now="$(app_op "$op")"
    record "grant_$(echo "$op" | tr 'A-Z' 'a-z')" "$now"
    [ "$now" = "allow" ] || echo "warning: $op did not read back as allow" >&2
  done
}

nearby() {
  local n
  n="$(sh_dev dumpsys package "$PKG" 2>/dev/null | tr -d '\r' \
    | grep -cE 'android.permission.BLUETOOTH_(ADVERTISE|CONNECT): granted=true' || true)"
  [ "${n:-0}" -ge 2 ] && echo granted || echo missing
}

grant_nearby() {
  sh_dev pm grant "$PKG" android.permission.BLUETOOTH_ADVERTISE || true
  sh_dev pm grant "$PKG" android.permission.BLUETOOTH_CONNECT || true
  record "grant_nearby" "$(nearby)"
}

exempt_battery() {
  sh_dev cmd deviceidle whitelist "+$PKG" >/dev/null 2>&1 || true
  local idle
  idle="$(sh_dev dumpsys deviceidle whitelist 2>/dev/null | tr -d '\r' | grep -c ",$PKG," || true)"
  record "exempt_battery" "$([ "${idle:-0}" -gt 0 ] && echo yes || echo no)"
}

revoke() {
  sh_dev appops set "$PKG" PROJECT_MEDIA default
  record "revoke_project_media" "$(project_media)"
  sh_dev appops set "$PKG" TURN_SCREEN_ON default
  record "revoke_turn_screen_on" "$(app_op TURN_SCREEN_ON)"
}

enable_input() {
  if [ "$(input_enabled)" = "yes" ]; then
    record "enable_input" "already on"
    return 0
  fi
  local list next
  list="$(sh_dev settings get secure enabled_accessibility_services 2>/dev/null | tr -d '\r')"
  if [ -z "$list" ] || [ "$list" = "null" ]; then next="$SERVICE_SHORT"; else next="$list:$SERVICE_SHORT"; fi
  # adb joins shell arguments into one device command line, so the value is checked first:
  # component names are package/class characters only (CLAUDE.md rule 7). Anything else stops.
  [[ "$next" =~ ^[A-Za-z0-9._/\$:]+$ ]] || die "unexpected characters in enabled_accessibility_services; enable Conduit Input by hand"
  sh_dev "settings put secure enabled_accessibility_services '$next'"
  sh_dev settings put secure accessibility_enabled 1
  sleep 2
  local now; now="$(input_enabled)"
  record "enable_input" "$now"
  if [ "$now" != "yes" ]; then
    echo "Android did not keep Conduit Input on. Turn it on by hand: Settings > Accessibility > Conduit Input" >&2
    echo "(Android 15/16 may first need: App info > ⋮ > Allow restricted settings)." >&2
  fi
}

cmd="${1:-check}"
case "$cmd" in
  check|install|grant|grant-nearby|enable-input|revoke|exempt-battery|all) ;;
  *) die "usage: $0 [check|install|grant|grant-nearby|enable-input|revoke|exempt-battery|all]" ;;
esac

S="$(serial)" || exit 1
mkdir -p "$OUT_DIR"
record "run" "$cmd $STAMP"
case "$cmd" in
  check) ;;
  install) install_apk ;;
  grant) grant ;;
  enable-input) enable_input ;;
  revoke) revoke ;;
  grant-nearby) grant_nearby ;;
  exempt-battery) exempt_battery ;;
  all) check; install_apk; grant; enable_input ;;
esac
check

cat <<'NEXT'

Next, by hand (record what you see):
  1. Conduit on the Mac: Mirror tab > "Try the no-adb mirror (beta)".
     Expect: no consent dialog on the phone, the whole screen on the Mac.
  2. Drag on the mirror and scroll with the trackpad: the phone should follow live.
  3. Lock the phone: on Android 16 the stream should keep going (the app-op exempts it).
  4. After the next phone restart (only when the Mac does not need the phone for internet),
     run `scripts/probes/anywhere-spike.sh check` again: project_media should still be allow.
NEXT
echo "Results: $OUT"
