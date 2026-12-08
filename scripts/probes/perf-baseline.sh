#!/usr/bin/env bash
# Phase 0 performance baseline for Conduit (Mac app + Android companion + transport).
#
# Mostly passive: it samples processes, sizes and phone dumpsys output, and never changes app
# settings. It is NOT read-only, though: `android` sends HOME key events, launches the companion
# UI (monkey) and resets its `gfxinfo` counters; `android-service` launches it and sends BACK;
# `transport` (and so `guided` and `mini`) quits and relaunches Conduit.app. Every command uses
# argument arrays, nothing leaves this Mac (adb is USB/loopback), and no notification, clipboard
# or key material is captured: dumpsys output is filtered to memory/CPU/wakelock/frame lines
# before it is stored.
#
# Usage:
#   scripts/probes/perf-baseline.sh route            # which pid/route the probes see (diagnostics)
#   scripts/probes/perf-baseline.sh sizes            # bundle / binary / FFI / APK sizes
#   scripts/probes/perf-baseline.sh android          # companion idle metrics (Mac connected)
#   scripts/probes/perf-baseline.sh mac <label>      # sample Conduit.app in its current state
#   scripts/probes/perf-baseline.sh guided           # everything, prompting for each scenario
#   scripts/probes/perf-baseline.sh mini             # instrumented ~7 min pass (Wi-Fi + failover)
#
# `guided` asks you to set up each scenario (Terminal prompt, or a local dialog when not run from
# a terminal), waits SETTLE_SECS, then samples. At the end it quits Conduit.app, runs the
# transport probe (crates/conduit-ffi/examples/rtt_probe.rs) and relaunches the app.
#
# Results: scripts/probes/results/perf-<timestamp>/ (filtered files + summary.tsv).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
APP="$ROOT/macos/.build/Conduit.app"
PKG="com.conduit.companion"
SETTLE_SECS="${SETTLE_SECS:-60}"
TOP_SAMPLES="${TOP_SAMPLES:-7}"   # first sample is discarded (no previous sample to diff against)
TOP_INTERVAL="${TOP_INTERVAL:-5}"
ANDROID_CPU_SECS="${ANDROID_CPU_SECS:-60}"
OUT="${OUT:-$ROOT/scripts/probes/results/perf-$(date +%Y%m%d-%H%M%S)}"
SUMMARY="$OUT/summary.tsv"

die() { echo "error: $*" >&2; exit 1; }
log() { printf '== %s\n' "$*"; }

ADB=""
# CONDUIT_ADB: probe-only override (e.g. a logging wrapper to audit which device each call hits).
for c in ${CONDUIT_ADB:+"$CONDUIT_ADB"} /opt/homebrew/bin/adb /usr/local/bin/adb "$HOME/Library/Android/sdk/platform-tools/adb"; do
  if [ -x "$c" ]; then ADB="$c"; break; fi
done

mkdir -p "$OUT"
[ -f "$SUMMARY" ] || printf 'metric\tscenario\tvalue\tsource\n' >"$SUMMARY"

row() { printf '%s\t%s\t%s\t%s\n' "$1" "$2" "$3" "$4" >>"$SUMMARY"; }

# ------------------------------------------------------------------ prompts

# ask <message>: returns 1 if nobody answered within 10 minutes.
ask() {
  local msg="$1"
  if [ -t 0 ]; then
    printf '\n>>> %s\n    Press Return when ready... ' "$msg"
    read -r _
    return 0
  fi
  echo "PROMPT: $msg"
  local esc="${msg//\\/\\\\}"
  esc="${esc//\"/\\\"}"
  local answer
  answer="$(/usr/bin/osascript -e "display dialog \"$esc\" with title \"Conduit perf baseline\" buttons {\"Skip\", \"OK\"} default button \"OK\" giving up after 600" 2>/dev/null || true)"
  case "$answer" in
    *"gave up:true"*|*"Skip"*|"") echo "PROMPT skipped/unanswered"; return 1 ;;
  esac
  return 0
}

# ------------------------------------------------------------------ helpers

# The one phone the probes may touch. CONDUIT_PHONE_SERIAL / ANDROID_SERIAL when set (must be an
# attached USB Android device with the companion installed); otherwise the single USB Android
# device (has `model:`; ADB gadgets such as an Arduino have none and are never queried) whose
# `adb -s <serial> shell pm path com.conduit.companion` succeeds. Zero or several: error.
# `adb devices -l` is a host query and touches no device.
serial() {
  [ -n "$ADB" ] || return 1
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
    0) echo "error: no USB Android device has $PKG installed (set CONDUIT_PHONE_SERIAL)" >&2; return 1 ;;
    *) echo "error: several USB phones have $PKG (${found[*]}); set CONDUIT_PHONE_SERIAL" >&2; return 1 ;;
  esac
}

# The staged app's pid, matched on the exact executable path (not a command-line substring).
app_pid() {
  ps -axo pid=,comm= 2>/dev/null | awk -v exe="$APP/Contents/MacOS/Conduit" '
    { pid = $1; sub(/^ *[0-9]+ +/, ""); if ($0 == exe) { print pid; exit } }' || true
}

# Classifies one peer address of the control socket: usb | wifi:<ip>.
classify_peer() {
  case "$1" in
    127.0.0.1|::1|localhost) echo usb ;;
    *) echo "wifi:$1" ;;
  esac
}

# usb | wifi:<ip> | none, from the app's ESTABLISHED control socket to :27777.
# lsof is the primary source: `netstat -p tcp` prints nothing at all under some bash builds
# (MacPorts /opt/local/bin/bash 5.3), which made every route look like "none".
app_route() {
  local pid="$1" peer=""
  [ -n "$pid" ] && [ "$pid" != 0 ] || { echo none; return 0; }
  # -Fn lines: n<local>-><peer>:27777 (IPv6 peers are bracketed).
  peer="$(lsof -nP -a -p "$pid" -iTCP:27777 -sTCP:ESTABLISHED -Fn 2>/dev/null | awk '
    /^n.*->.*:27777$/ { s = substr($0, 2); sub(/^.*->/, "", s); sub(/:27777$/, "", s); gsub(/[][]/, "", s); print s; exit }' || true)"
  if [ -z "$peer" ]; then
    # Fallback: no `-p tcp`; the process column reads "<name>:<pid>".
    peer="$(netstat -anv 2>/dev/null | awk -v p=":$pid" '
      $1 ~ /^tcp/ && $6 == "ESTABLISHED" && $5 ~ /\.27777$/ {
        for (i = 7; i <= NF; i++) if ($i ~ (p "$")) { s = $5; sub(/\.27777$/, "", s); print s; exit }
      }' || true)"
  fi
  if [ -n "$peer" ]; then classify_peer "$peer"; else echo none; fi
}

bytes_h() { awk -v b="$1" 'BEGIN { printf "%.1f MiB", b / 1048576 }'; }

# ------------------------------------------------------------------ sizes

cmd_sizes() {
  log "sizes"
  local f="$OUT/sizes.txt"
  {
    echo "# git"; git -C "$ROOT" rev-parse HEAD || true; git -C "$ROOT" status --short | head -20 || true
    echo "# app bundle"; du -sk "$APP" 2>/dev/null || true
    ls -l "$APP/Contents/MacOS/" 2>/dev/null || true
    ls -l "$APP/Contents/Resources/" 2>/dev/null || true
    lipo -info "$APP/Contents/MacOS/Conduit" 2>/dev/null || true
    size "$APP/Contents/MacOS/Conduit" 2>/dev/null || true
    echo "# ffi"; ls -l "$ROOT/macos/Libs/libconduit_ffi.a" || true; lipo -info "$ROOT/macos/Libs/libconduit_ffi.a" || true
    ls -l "$ROOT"/target/*-apple-darwin/release/libconduit_ffi.{a,dylib} 2>/dev/null || true
    echo "# cargo release profile"; awk '/^\[profile/{p=1} p' "$ROOT/Cargo.toml"
    echo "# apks"; ls -l "$ROOT"/android/app/build/outputs/apk/*/*.apk 2>/dev/null || true
    echo "# android build flags"
    grep -nE "isMinifyEnabled|isShrinkResources|proguardFiles|abiFilters|signingConfig" "$ROOT/android/app/build.gradle.kts" || true
    grep -nE "enableR8|r8|minify" "$ROOT/android/gradle.properties" || echo "(no R8 keys in gradle.properties)"
  } >"$f" 2>&1

  local kb
  kb="$(du -sk "$APP" 2>/dev/null | awk '{print $1}' || true)"
  [ -z "$kb" ] || row "Conduit.app bundle" "Release" "$(awk -v k="$kb" 'BEGIN{printf "%.1f MiB", k/1024}')" "du -sk"
  local b
  for name in Conduit Conduit.debug.dylib __preview.dylib; do
    if [ -f "$APP/Contents/MacOS/$name" ]; then
      b="$(stat -f %z "$APP/Contents/MacOS/$name")"
      row "Contents/MacOS/$name" "Release" "$(bytes_h "$b")" "stat"
    fi
  done
  if [ -f "$ROOT/macos/Libs/libconduit_ffi.a" ]; then
    b="$(stat -f %z "$ROOT/macos/Libs/libconduit_ffi.a")"
    row "macos/Libs/libconduit_ffi.a" "linked" "$(bytes_h "$b") ($(lipo -archs "$ROOT/macos/Libs/libconduit_ffi.a" 2>/dev/null || true))" "stat + lipo"
  fi
  for t in aarch64 x86_64; do
    for ext in a dylib; do
      local p="$ROOT/target/$t-apple-darwin/release/libconduit_ffi.$ext"
      [ ! -f "$p" ] || row "libconduit_ffi.$ext ($t release)" "-" "$(bytes_h "$(stat -f %z "$p")")" "stat"
    done
  done
  for apk in "$ROOT"/android/app/build/outputs/apk/*/*.apk; do
    [ ! -f "$apk" ] || row "APK $(basename "$apk")" "-" "$(bytes_h "$(stat -f %z "$apk")")" "stat"
  done
}

# ------------------------------------------------------------------ Mac sampling

cmd_mac() {
  local label="${1:?label}"
  local pid; pid="$(app_pid)"
  [ -n "$pid" ] || die "Conduit.app is not running"
  local d="$OUT/mac-$label"; mkdir -p "$d"
  log "mac $label (pid $pid): settle ${SETTLE_SECS}s, then sample"
  sleep "$SETTLE_SECS"
  local route; route="$(app_route "$pid")"
  echo "$route" >"$d/route.txt"

  top -l "$TOP_SAMPLES" -s "$TOP_INTERVAL" -c d -stats pid,cpu,idlew,th,mem -pid "$pid" >"$d/top.txt" 2>&1 || true
  # Rows whose first field is the pid; skip the first (undiffed) sample.
  local stats
  stats="$(awk -v pid="$pid" -v iv="$TOP_INTERVAL" '
    $1 == pid { n++; if (n == 1) next; c += $2; w += $3; th = $4; m++ }
    END { if (m) printf "%.2f %.1f %s", c/m, w/m/iv, th; else print "na na na" }' "$d/top.txt")"
  local cpu wake th
  read -r cpu wake th <<<"$stats"

  footprint -p "$pid" >"$d/footprint.txt" 2>&1 || footprint "$pid" >"$d/footprint.txt" 2>&1 || true
  vmmap --summary "$pid" >"$d/vmmap.txt" 2>&1 || true
  ps -o pid=,rss=,%cpu= -p "$pid" >"$d/ps.txt" 2>&1 || true
  local threads; threads="$(ps -M -p "$pid" 2>/dev/null | tail -n +2 | wc -l | tr -d ' ')"
  local rss_kb; rss_kb="$(awk '{print $2}' "$d/ps.txt")"
  local fp; fp="$(grep -m1 -E "^Physical footprint:" "$d/vmmap.txt" | awk -F: '{gsub(/^ +/, "", $2); print $2}')"
  local fp_peak; fp_peak="$(grep -m1 -E "^Physical footprint \(peak\):" "$d/vmmap.txt" | awk -F: '{gsub(/^ +/, "", $2); print $2}')"

  row "Mac physical footprint" "$label" "${fp:-na} (peak ${fp_peak:-na})" "vmmap --summary"
  row "Mac RSS" "$label" "$(awk -v k="${rss_kb:-0}" 'BEGIN{printf "%.1f MiB", k/1024}')" "ps -o rss"
  row "Mac CPU (avg of $((TOP_SAMPLES - 1))x${TOP_INTERVAL}s)" "$label" "${cpu}%" "top -c d"
  row "Mac idle wakeups/s" "$label" "$wake" "top -c d idlew"
  row "Mac threads" "$label" "$threads (top: $th)" "ps -M"
  row "Mac tunnel route" "$label" "$route" "lsof :27777"
  echo "   route=$route cpu=${cpu}% wakeups/s=$wake threads=$threads footprint=${fp:-na}"
}

# ------------------------------------------------------------------ Android sampling

cmd_android() {
  local s; s="$(serial)" || true
  [ -n "${s:-}" ] || die "no USB phone in adb devices -l"
  local d="$OUT/android"; mkdir -p "$d"
  local a=("$ADB" -s "$s")
  local pid; pid="$("${a[@]}" shell pidof "$PKG" | tr -d '\r' || true)"
  [ -n "$pid" ] || die "$PKG is not running on the phone"
  log "android $s pid $pid"
  "${a[@]}" shell getprop ro.build.version.release >"$d/device.txt"
  "${a[@]}" shell getprop ro.build.display.id >>"$d/device.txt"
  "${a[@]}" shell dumpsys package "$PKG" | grep -E "versionName|pkgFlags|lastUpdateTime" >>"$d/device.txt" || true
  "${a[@]}" shell dumpsys power | grep -E "mWakefulness=|mIsPowered=|mPlugType=" >>"$d/device.txt" || true
  local mac_route="none"; local mp; mp="$(app_pid)"; [ -n "$mp" ] && mac_route="$(app_route "$mp")"
  echo "mac_route=$mac_route" >>"$d/device.txt"

  # Make sure the companion UI is in the background for the idle numbers.
  "${a[@]}" shell input keyevent KEYCODE_HOME >/dev/null 2>&1 || true
  sleep 5

  # CPU over ANDROID_CPU_SECS from /proc/<pid>/stat utime+stime (USER_HZ = 100).
  local t1 t2
  t1="$("${a[@]}" shell cat "/proc/$pid/stat" | awk '{print $14 + $15}')"
  sleep "$ANDROID_CPU_SECS"
  t2="$("${a[@]}" shell cat "/proc/$pid/stat" | awk '{print $14 + $15}')"
  local cpu; cpu="$(awk -v a="$t1" -v b="$t2" -v s="$ANDROID_CPU_SECS" 'BEGIN { printf "%.3f", (b - a) / s }')"
  local ticks=$((t2 - t1))

  # Raw dumpsys output stays in memory and is filtered before anything is written: keep only the
  # App Summary (no object/database names). printf, not <<<, which bash 3.2 backs with a temp file;
  # awk reads to the end so the writer never takes SIGPIPE under pipefail.
  local raw
  raw="$("${a[@]}" shell dumpsys meminfo "$PKG")"
  printf '%s\n' "$raw" | awk '!done && /App Summary/{p=1} !done && p{print} /TOTAL PSS:/{done=1}' >"$d/meminfo.txt"
  printf '%s\n' "$raw" | grep -E "^ +(Native Heap|Dalvik Heap|TOTAL) " >>"$d/meminfo.txt" || true
  "${a[@]}" shell cat "/proc/$pid/status" | grep -E "^(Threads|VmRSS|VmHWM):" >"$d/status.txt" || true
  "${a[@]}" shell top -H -b -n 1 -p "$pid" >"$d/top-threads.txt" 2>&1 || true
  # Held wake locks (the "Wake Locks: size=N" section) vs. the system's acquisition history.
  raw="$("${a[@]}" shell dumpsys power 2>&1 || true)"
  printf '%s\n' "$raw" | awk '/^Wake Locks: size=/{p=1; print; next} p && /^ *$/{p=0} p' >"$d/wakelocks-held.txt" || true
  printf '%s\n' "$raw" | grep -i -E "com\.conduit" | grep -E " ACQ | REL " >"$d/wakelock-history.txt" || true
  raw=""
  "${a[@]}" shell dumpsys alarm | grep -i -E "conduit" >"$d/alarms.txt" || true
  "${a[@]}" shell dumpsys jobscheduler | grep -i -E "com\.conduit" >"$d/jobs.txt" || true
  "${a[@]}" shell dumpsys activity services "$PKG" | grep -E "ServiceRecord|isForeground=" >"$d/services.txt" || true

  local pss native java gfx code threads
  pss="$(awk '/TOTAL PSS:/{print $3; exit}' "$d/meminfo.txt")"
  java="$(awk '/Java Heap:/{print $3; exit}' "$d/meminfo.txt")"
  native="$(awk '/Native Heap:/{print $3; exit}' "$d/meminfo.txt")"
  code="$(awk '/ Code:/{print $2; exit}' "$d/meminfo.txt")"
  gfx="$(awk '/Graphics:/{print $2; exit}' "$d/meminfo.txt")"
  threads="$(awk '/^Threads:/{print $2}' "$d/status.txt")"
  local kb2mb='BEGIN { if (v == "") print "na"; else printf "%.1f MiB", v / 1024 }'
  row "Android Total PSS" "idle, bg, Mac $mac_route" "$(awk -v v="$pss" "$kb2mb")" "dumpsys meminfo"
  row "Android Java (Dalvik/ART) heap" "idle" "$(awk -v v="$java" "$kb2mb")" "dumpsys meminfo App Summary"
  row "Android Native heap" "idle" "$(awk -v v="$native" "$kb2mb")" "dumpsys meminfo App Summary"
  row "Android Code" "idle" "$(awk -v v="$code" "$kb2mb")" "dumpsys meminfo App Summary"
  row "Android Graphics" "idle" "$(awk -v v="$gfx" "$kb2mb")" "dumpsys meminfo App Summary"
  row "Android CPU (${ANDROID_CPU_SECS}s avg, % of one core)" "idle, bg" "${cpu}% (${ticks} ticks)" "/proc/pid/stat"
  row "Android threads" "idle" "${threads:-na}" "/proc/pid/status"
  row "Android RSS (shared incl.)" "idle" "$(awk '/^VmRSS:/{printf "%.1f MiB", $2/1024}' "$d/status.txt")" "/proc/pid/status"
  row "Android held wake locks (conduit)" "idle" "$(grep -c -i "conduit" "$d/wakelocks-held.txt" || true) held; $(wc -l <"$d/wakelock-history.txt" | tr -d ' ') ACQ/REL lines in system history" "dumpsys power"
  row "Android alarms (conduit)" "idle" "$(wc -l <"$d/alarms.txt" | tr -d ' ')" "dumpsys alarm | grep conduit"
  row "Android jobs (conduit)" "idle" "$(wc -l <"$d/jobs.txt" | tr -d ' ')" "dumpsys jobscheduler | grep conduit"
  row "Android CompanionService running" "idle" "$(grep -q "CompanionService" "$d/services.txt" && echo yes || echo NO)" "dumpsys activity services"

  # Frame stats: open the companion UI, let launch finish, then count 10 s of steady-state
  # frames (screen must be on and unlocked). A static screen should render ~0 frames.
  "${a[@]}" shell monkey -p "$PKG" -c android.intent.category.LAUNCHER 1 >/dev/null 2>&1 || true
  sleep 4
  "${a[@]}" shell dumpsys gfxinfo "$PKG" reset >/dev/null 2>&1 || true
  sleep 10
  { "${a[@]}" shell dumpsys gfxinfo "$PKG" 2>&1 || true; } \
    | grep -E "Total frames rendered|Janky frames|percentile|Number (Missed|High|Slow|Frame)|Refresh rate" \
    | head -20 >"$d/gfxinfo.txt" || true
  "${a[@]}" shell dumpsys SurfaceFlinger --display-id 2>/dev/null | head -3 >"$d/display.txt" || true
  "${a[@]}" shell input keyevent KEYCODE_HOME >/dev/null 2>&1 || true
  local frames janky p50 p90
  frames="$(awk -F: '/Total frames rendered/{gsub(/ /,"",$2); print $2; exit}' "$d/gfxinfo.txt")"
  janky="$(awk -F: '/Janky frames/ && !/legacy/{sub(/^ +/,"",$2); print $2; exit}' "$d/gfxinfo.txt")"
  p50="$(awk -F: '/^50th percentile/{gsub(/ /,"",$2); print $2; exit}' "$d/gfxinfo.txt")"
  p90="$(awk -F: '/^90th percentile/{gsub(/ /,"",$2); print $2; exit}' "$d/gfxinfo.txt")"
  row "Android frames rendered (10 s steady-state foreground UI)" "fg" "${frames:-na}" "dumpsys gfxinfo"
  row "Android janky frames" "fg" "${janky:-na}" "dumpsys gfxinfo"
  row "Android frame time p50 / p90" "fg" "${p50:-na} / ${p90:-na}" "dumpsys gfxinfo"
  echo "   pss=$pss KB cpu=${cpu}% threads=$threads frames=$frames"
}

# ------------------------------------------------------------------ Android service-only

# Companion with MainActivity finished (Back), Mac connected over USB, screen off.
cmd_android_service() {
  local s; s="$(serial)" || true
  [ -n "${s:-}" ] || die "no USB phone in adb devices -l"
  local d="$OUT/android-service"; mkdir -p "$d"
  local a=("$ADB" -s "$s")
  local pid; pid="$("${a[@]}" shell pidof "$PKG" | tr -d '\r' || true)"
  [ -n "$pid" ] || die "$PKG is not running on the phone"
  local mp mac_route="none"; mp="$(app_pid)"; [ -n "$mp" ] && mac_route="$(app_route "$mp")"
  log "android service-only (pid $pid, Mac $mac_route)"

  ask "Service-only Android baseline: wake and UNLOCK the phone (screen ON). The script opens Conduit on the phone and closes it with Back." || return 0
  "${a[@]}" shell monkey -p "$PKG" -c android.intent.category.LAUNCHER 1 >/dev/null 2>&1 || true
  sleep 3
  "${a[@]}" shell input keyevent KEYCODE_BACK >/dev/null 2>&1 || true
  sleep 2
  # Count task-history entries (`Hist #n: ActivityRecord{... MainActivity`), not every line that
  # mentions the activity (orientation sources etc.).
  local acts; acts="$("${a[@]}" shell dumpsys activity activities | grep -cE "Hist +#[0-9]+:.*$PKG/\.MainActivity" || true)"
  echo "mainactivity_records_after_back=$acts" >"$d/activity.txt"
  if [ "${acts:-0}" != 0 ]; then
    "${a[@]}" shell input keyevent KEYCODE_BACK >/dev/null 2>&1 || true
    sleep 2
    acts="$("${a[@]}" shell dumpsys activity activities | grep -cE "Hist +#[0-9]+:.*$PKG/\.MainActivity" || true)"
    echo "mainactivity_records_after_second_back=$acts" >>"$d/activity.txt"
  fi
  ask "Now press the phone's power button so the screen is OFF (cable stays in). Click OK, then wait about ${ANDROID_CPU_SECS}s." || true
  sleep 10
  "${a[@]}" shell dumpsys power | grep -E "mWakefulness=" >>"$d/activity.txt" || true

  local t1 t2
  t1="$("${a[@]}" shell cat "/proc/$pid/stat" | awk '{print $14 + $15}')"
  sleep "$ANDROID_CPU_SECS"
  t2="$("${a[@]}" shell cat "/proc/$pid/stat" | awk '{print $14 + $15}')"
  local cpu; cpu="$(awk -v a="$t1" -v b="$t2" -v s="$ANDROID_CPU_SECS" 'BEGIN { printf "%.3f", (b - a) / s }')"
  "${a[@]}" shell dumpsys meminfo "$PKG" | awk '!done && /App Summary/{p=1} !done && p{print} /TOTAL PSS:/{done=1}' >"$d/meminfo.txt"
  "${a[@]}" shell cat "/proc/$pid/status" | grep -E "^(Threads|VmRSS|VmHWM):" >"$d/status.txt" || true
  "${a[@]}" shell top -H -b -n 1 -p "$pid" >"$d/top-threads.txt" 2>&1 || true
  local now_pid; now_pid="$("${a[@]}" shell pidof "$PKG" | tr -d '\r')"

  local kb2mb='BEGIN { if (v == "") print "na"; else printf "%.1f MiB", v / 1024 }'
  local sc="service-only, screen off, Mac $mac_route"
  row "Android Total PSS" "$sc" "$(awk -v v="$(awk '/TOTAL PSS:/{print $3; exit}' "$d/meminfo.txt")" "$kb2mb")" "dumpsys meminfo"
  row "Android Graphics" "$sc" "$(awk -v v="$(awk '/Graphics:/{print $2; exit}' "$d/meminfo.txt")" "$kb2mb")" "App Summary"
  row "Android Native heap" "$sc" "$(awk -v v="$(awk '/Native Heap:/{print $3; exit}' "$d/meminfo.txt")" "$kb2mb")" "App Summary"
  row "Android Java heap" "$sc" "$(awk -v v="$(awk '/Java Heap:/{print $3; exit}' "$d/meminfo.txt")" "$kb2mb")" "App Summary"
  row "Android CPU (${ANDROID_CPU_SECS}s avg, % of one core)" "$sc" "${cpu}% ($((t2 - t1)) ticks)" "/proc/pid/stat"
  row "Android threads" "$sc" "$(awk '/^Threads:/{print $2}' "$d/status.txt")" "/proc/pid/status"
  row "Android MainActivity records" "$sc" "$acts" "dumpsys activity activities"
  row "Android companion pid stable" "$sc" "$([ "$now_pid" = "$pid" ] && echo "yes ($pid)" || echo "no ($pid -> $now_pid)")" "pidof"
  echo "   pss=$(awk '/TOTAL PSS:/{print $3; exit}' "$d/meminfo.txt") KB cpu=${cpu}% activity_records=$acts"
}

# ------------------------------------------------------------------ transport probe

cmd_transport() {
  local probe="$ROOT/target/release/examples/rtt_probe"
  log "building rtt_probe"
  (cd "$ROOT" && cargo build -q -p conduit-ffi --example rtt_probe --release)
  local bundle_id; bundle_id="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$APP/Contents/Info.plist")"
  log "quitting Conduit.app (the probe needs the phone's control session)"
  /usr/bin/osascript -e "tell application id \"$bundle_id\" to quit" >/dev/null 2>&1 || true
  for _ in $(seq 1 50); do [ -z "$(app_pid)" ] && break; sleep 0.2; done
  [ -z "$(app_pid)" ] || die "Conduit.app did not quit"
  ask "The transport probe needs Conduit's session key. macOS will ask whether 'security' may use it: click Allow (not Always Allow). Keep the USB cable plugged in and Wireless on in the phone app." || true
  local rc=0
  "$probe" "$@" 2>&1 | tee "$OUT/transport.txt" || rc=$?
  log "relaunching Conduit.app"
  open "$APP"
  grep '^RESULT ' "$OUT/transport.txt" | sed 's/^RESULT //' >"$OUT/transport-results.txt" || true
  grep -E '^(ERROR|TCPPROBE|PHONE|ENDPOINTS) ' "$OUT/transport.txt" >"$OUT/transport-diag.txt" || true
  return "$rc"
}

# Instrumented mini pass (~6-8 min): service-only Android baseline with the app connected over
# USB, then (app quit) 20 s Wi-Fi idle, 256 MiB Wi-Fi upload + download, and 5 failover cycles
# (3 screen on, 2 screen off). Override with MINI_SIZE_MIB / MINI_SCREEN_PLAN.
cmd_mini() {
  log "mini pass, results in $OUT"
  git -C "$ROOT" rev-parse HEAD >"$OUT/commit.txt"
  local s; s="$(serial)" || die "could not pick the phone (see above)"
  log "phone serial: $s (every device-level adb command uses -s $s)"
  [ -n "$(app_pid)" ] || die "start Conduit.app first (scripts/run-macos.sh --release)"
  local r
  if ! r="$(wait_route usb 30)"; then
    # Not steadily on USB: find out whether this Mac's key still matches the phone's. The check
    # dials the phone over its own adb forward (loopback), so LanAccessGuard never counts it.
    log "Conduit.app is not steadily on USB (route=$r); checking the pairing"
    (cd "$ROOT" && cargo build -q -p conduit-ffi --example rtt_probe --release)
    local probe="$ROOT/target/release/examples/rtt_probe"
    CONDUIT_PHONE_SERIAL="$s" "$probe" --pairing-check | tee -a "$OUT/preflight.txt" || true
    CONDUIT_PHONE_SERIAL="$s" "$probe" --auth-check | tee -a "$OUT/preflight.txt" || true
    if grep -q "BadProof" "$OUT/preflight.txt"; then
      die "the phone rejects this Mac's key (BadProof): re-pair Mac and phone (Pair Phone via QR...), wait for Conduit.app to show USB, then rerun"
    fi
    die "Conduit.app (pid $(app_pid)) is not connected over USB: route=$r (plug in the cable; check for a Keychain prompt; '$0 route' diagnoses)"
  fi
  cmd_android_service
  CONDUIT_PHONE_SERIAL="$s" cmd_transport --bench wifi --idle-secs 20 --size-mib "${MINI_SIZE_MIB:-256}" \
    --screen-plan "${MINI_SCREEN_PLAN:-on,on,on,off,off}" --failover-wait-secs 30 \
    --replug-cycles 1 --replug-observe-secs 20 || true
  log "done: $OUT"
  echo "--- RESULT lines"; cat "$OUT/transport-results.txt" 2>/dev/null || true
  echo "--- summary.tsv"; cat "$SUMMARY"
}

# ------------------------------------------------------------------ guided run

wait_route() { # wait_route <want: usb|wifi> <secs>
  # The control socket exists for ~50 ms during every failed handshake, so one sample can be
  # a reconnect loop. Require 3 consecutive matching samples, 1 s apart.
  local want="$1" secs="$2" pid r streak=0
  for _ in $(seq 1 "$secs"); do
    pid="$(app_pid)"; r="$(app_route "${pid:-0}")"
    case "$r" in
      "$want"*) streak=$((streak + 1)); [ "$streak" -ge 3 ] && { echo "$r"; return 0; } ;;
      *) streak=0 ;;
    esac
    sleep 1
  done
  echo "${r:-none}"; return 1
}

cmd_guided() {
  log "results in $OUT"
  git -C "$ROOT" rev-parse HEAD >"$OUT/commit.txt"
  cmd_sizes
  [ -n "$(app_pid)" ] || die "start Conduit.app first (scripts/run-macos.sh --release)"
  local start_route
  start_route="$(wait_route usb 30)" \
    || die "Conduit.app (pid $(app_pid)) is not connected over USB: route=$start_route (check for a Keychain prompt; run '$0 route' to diagnose)"
  cmd_android

  ask "Scenario A: USB connected, Conduit Workspace window CLOSED (menu bar only). Click OK; sampling starts after ${SETTLE_SECS}s." && cmd_mac A-usb-closed
  ask "Scenario B: open the Conduit Workspace on HOME and leave it in front. Click OK." && cmd_mac B-usb-home
  ask "Scenario C: switch the Workspace to APPS (let icons load). Click OK." && cmd_mac C-usb-apps
  ask "Scenario D: switch the Workspace to FILES. Click OK." && cmd_mac D-usb-files
  ask "Scenario E: switch the Workspace to SETTINGS. Click OK." && cmd_mac E-usb-settings
  ask "Scenario F: start PC MODE and leave it running idle on the phone home screen. Click OK." && cmd_mac F-usb-pcmode
  if ask "Scenario G: stop PC Mode, CLOSE the Workspace window, then UNPLUG the USB cable. Click OK."; then
    local r; r="$(wait_route wifi 45)" || true
    row "App route 45 s after unplug" "G" "$r" "lsof :27777"
    cmd_mac G-wifi-closed
    if ask "Replug check: plug the USB cable back in now, then click OK. The app is watched for 60 s."; then
      local back; back="$(wait_route usb 60)" && row "App replug -> USB within 60 s" "G" "yes ($back)" "lsof :27777" \
        || row "App replug -> USB within 60 s" "G" "no, stayed on $back" "lsof :27777"
    fi
  fi
  cmd_transport --bench usb,wifi --idle-secs 60 --size-mib 1024 --failover-cycles 5 --replug-cycles 3 --replug-observe-secs 60 || true
  log "done: $SUMMARY"
}

cmd_route() {
  local pid; pid="$(app_pid)"
  echo "shell=$BASH ($BASH_VERSION) app=$APP"
  echo "pid=${pid:-none} route=$(app_route "${pid:-0}")"
  [ -n "$pid" ] && lsof -nP -a -p "$pid" -iTCP:27777 2>/dev/null | tail -n +2 || true
}

case "${1:-}" in
  route) cmd_route; exit 0 ;;
  phone) serial; exit $? ;;
  mini) ANDROID_CPU_SECS="${ANDROID_CPU_SECS_MINI:-30}" cmd_mini ;;
  android-service) cmd_android_service ;;
  sizes) cmd_sizes ;;
  android) cmd_android ;;
  mac) shift; cmd_mac "$@" ;;
  transport) shift; cmd_transport "$@" ;;
  guided) cmd_guided ;;
  *) echo "usage: $0 route|sizes|android|android-service|mac <label>|transport [probe args]|guided|mini" >&2; exit 2 ;;
esac
echo "results: $OUT"
