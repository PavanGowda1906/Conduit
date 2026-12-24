#!/usr/bin/env bash
# Release-build measurements of the Linux app (`conduit`, linux/conduit-gtk) with no phone involved.
#
# Usage: bash linux/scripts/probes/perf-linux.sh [options] [sizes|startup|idle|all]   (default: all)
#   --build           cargo build --release the linux workspace first (otherwise the existing binary is used)
#   --runs N          startup launches to time (default 5; the median is reported)
#   --idle-secs N     idle CPU window (default 30)
#   --settle-secs N   wait after the first window before sampling RSS/CPU (default 10)
#   --real-profile    use your real XDG config/data/cache/state dirs (default: a throwaway profile, so the app
#                     is unpaired and never dials a phone over Wi-Fi)
#   --record [LABEL]  append the results to docs/perf/linux-<date>.md (nothing is written without it)
#
# What is measured:
#   sizes    binary size (and stripped size when `strip` exists), linked shared libraries count
#   startup  launch -> first window, from the `conduit-trace: first-window` stderr line the app prints when
#            CONDUIT_TRACE_STARTUP=1, or (fallback, Hyprland only) when `hyprctl clients` first lists its pid
#            (warm page cache; dropping caches needs root and is not done here)
#   idle     VmRSS / VmHWM / RssAnon / RssFile / VmSwap / threads from /proc after settling, and CPU % over the idle window from
#            /proc/<pid>/stat utime+stime
#
# Safety and privacy: no adb command is run. The app is started with CONDUIT_PHONE_SERIAL pinned to a serial
# that is never attached, so its selector finds "no phone" and addresses no device. Only the trace lines
# matching `^conduit-trace:` are read from stderr; the captured stderr is deleted afterwards and never copied
# into results. Output holds timings, sizes and counts only. The script refuses to run while another
# `conduit` instance is up (GApplication single-instance would hand the launch to it).
#
# App contract (for the integrator): with CONDUIT_TRACE_STARTUP=1 the app writes one line to stderr when its
# main window is first mapped:  `conduit-trace: first-window ms=<milliseconds since process start>`
# The `ms=` field is optional; without it the script uses its own launch timestamp.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
MANIFEST="$ROOT/linux/Cargo.toml"
BIN="${CONDUIT_BIN:-$ROOT/linux/target/release/conduit}"
RUNS=5
IDLE_SECS=30
SETTLE_SECS=10
REAL_PROFILE=0
RECORD=0
LABEL=""
BUILD=0
CMD=all
NO_PHONE_SERIAL="conduit-perf-no-phone"

die() { echo "error: $*" >&2; exit 1; }
log() { printf '== %s\n' "$*" >&2; }
is_uint() { [[ "$1" =~ ^[0-9]+$ ]]; }

while (($#)); do
  case "$1" in
    --build) BUILD=1 ;;
    --runs) shift; is_uint "${1:-}" && [ "$1" -ge 1 ] || die "--runs needs a positive integer"; RUNS="$1" ;;
    --idle-secs) shift; is_uint "${1:-}" && [ "$1" -ge 1 ] || die "--idle-secs needs a positive integer"; IDLE_SECS="$1" ;;
    --settle-secs) shift; is_uint "${1:-}" || die "--settle-secs needs an integer"; SETTLE_SECS="$1" ;;
    --real-profile) REAL_PROFILE=1 ;;
    --record)
      RECORD=1
      if [ $# -ge 2 ] && [[ "$2" =~ ^[A-Za-z0-9._-]+$ ]] && [[ ! "$2" =~ ^(sizes|startup|idle|all)$ ]]; then LABEL="$2"; shift; fi ;;
    sizes|startup|idle|all) CMD="$1" ;;
    -h|--help) sed -n '2,29p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) die "unknown argument: $1 (see --help)" ;;
  esac
  shift
done

if [ "$BUILD" = 1 ]; then
  command -v cargo >/dev/null 2>&1 || die "cargo not found"
  log "building release binary"
  cargo build --release --manifest-path "$MANIFEST" -p conduit-gtk >&2
fi
[ -x "$BIN" ] || die "no release binary at $BIN (pass --build, or set CONDUIT_BIN)"

WORK="$(mktemp -d "${TMPDIR:-/tmp}/conduit-perf.XXXXXX")"
APP_PID=""
cleanup() {
  stop_app
  rm -rf -- "$WORK"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

RESULTS=()   # "metric<TAB>value" rows
result() { RESULTS+=("$1"$'\t'"$2"); printf '%-28s %s\n' "$1" "$2"; }

now_ns() { date +%s%N; }

# Pids of running processes whose executable is exactly $BIN (not a command-line substring).
running_pids() {
  local d exe
  for d in /proc/[0-9]*; do
    exe="$(readlink "$d/exe" 2>/dev/null || true)"
    [ "$exe" = "$BIN" ] && printf '%s\n' "${d#/proc/}"
  done
  return 0
}

stop_app() {
  local pid="$APP_PID" i
  [ -n "$pid" ] || return 0
  APP_PID=""
  kill -TERM "$pid" 2>/dev/null || return 0
  for i in $(seq 50); do
    kill -0 "$pid" 2>/dev/null || { wait "$pid" 2>/dev/null || true; return 0; }
    sleep 0.1
  done
  kill -KILL "$pid" 2>/dev/null || true
  wait "$pid" 2>/dev/null || true
}

# start_app <stderr file>: launches the app in the background and sets APP_PID.
start_app() {
  local errfile="$1" prof
  local -a env_args=(CONDUIT_TRACE_STARTUP=1 "CONDUIT_PHONE_SERIAL=$NO_PHONE_SERIAL" "ANDROID_SERIAL=$NO_PHONE_SERIAL")
  if [ "$REAL_PROFILE" = 0 ]; then
    prof="$WORK/profile"
    mkdir -p "$prof/config" "$prof/data" "$prof/cache" "$prof/state"
    env_args+=("XDG_CONFIG_HOME=$prof/config" "XDG_DATA_HOME=$prof/data" "XDG_CACHE_HOME=$prof/cache" "XDG_STATE_HOME=$prof/state")
  fi
  env "${env_args[@]}" "$BIN" 2>"$errfile" >/dev/null &
  APP_PID=$!
}

# Hyprland fallback: is a toplevel owned by APP_PID mapped? (Used only when the app prints no trace line.)
hypr_mapped() {
  [ -n "${HYPRLAND_INSTANCE_SIGNATURE:-}" ] && command -v hyprctl >/dev/null 2>&1 || return 1
  hyprctl clients -j 2>/dev/null | grep -q "\"pid\": $APP_PID,"
}

# wait_first_window <stderr file> <start ns> <timeout s>: prints "<elapsed ms> <method>", or returns 1.
# method is "trace" (the app's own CONDUIT_TRACE_STARTUP line) or "hyprctl" (window mapped per the
# compositor, polled about every 15-20 ms, so it includes compositor latency and poll granularity).
wait_first_window() {
  local errfile="$1" t0="$2" limit="$3" deadline line ms
  deadline=$(( $(now_ns) + limit * 1000000000 ))
  while [ "$(now_ns)" -lt "$deadline" ]; do
    line="$(grep -m1 '^conduit-trace: first-window' "$errfile" 2>/dev/null || true)"
    if [ -n "$line" ]; then
      local t1; t1="$(now_ns)"
      ms="$(sed -n 's/.*[[:space:]]ms=\([0-9][0-9.]*\).*/\1/p' <<<"$line")"
      if [ -n "$ms" ]; then printf '%s trace\n' "$ms"; else printf '%s trace\n' $(( (t1 - t0) / 1000000 )); fi
      return 0
    fi
    if hypr_mapped; then
      printf '%s hyprctl\n' $(( ($(now_ns) - t0) / 1000000 ))
      return 0
    fi
    kill -0 "$APP_PID" 2>/dev/null || return 1
    sleep 0.005
  done
  return 1
}

median() { sort -n | awk '{ a[NR] = $1 } END { if (NR == 0) exit 1; if (NR % 2) print a[(NR + 1) / 2]; else printf "%.1f\n", (a[NR / 2] + a[NR / 2 + 1]) / 2 }'; }

need_display() {
  [ -n "${WAYLAND_DISPLAY:-}" ] || [ -n "${DISPLAY:-}" ] || die "no WAYLAND_DISPLAY or DISPLAY; run inside a graphical session"
}

need_not_running() {
  local p; p="$(running_pids)"
  [ -z "$p" ] || die "conduit is already running (pid $(tr '\n' ' ' <<<"$p")); quit it first"
}

bytes_h() { awk -v b="$1" 'BEGIN { printf "%.2f MiB", b / 1048576 }'; }

# ------------------------------------------------------------------ sizes

cmd_sizes() {
  log "sizes"
  local sz; sz="$(stat -c %s "$BIN")"
  result "binary_bytes" "$sz ($(bytes_h "$sz"))"
  if command -v strip >/dev/null 2>&1; then
    strip -o "$WORK/conduit.stripped" "$BIN" 2>/dev/null && {
      local ss; ss="$(stat -c %s "$WORK/conduit.stripped")"
      result "binary_stripped_bytes" "$ss ($(bytes_h "$ss"))"
    }
  fi
  if command -v ldd >/dev/null 2>&1; then
    result "shared_libs" "$(ldd "$BIN" 2>/dev/null | grep -c '=>' || true)"
  fi
}

# ------------------------------------------------------------------ startup

cmd_startup() {
  need_display; need_not_running
  log "startup: $RUNS launches (warm cache)"
  local i t0 ms out method="" errfile samples="" failures=0
  for i in $(seq "$RUNS"); do
    errfile="$WORK/stderr-$i"
    t0="$(now_ns)"
    start_app "$errfile"
    if out="$(wait_first_window "$errfile" "$t0" 20)"; then
      ms="${out%% *}"; method="${out#* }"
      samples+="$ms"$'\n'
      log "run $i: ${ms} ms ($method)"
    else
      failures=$((failures + 1))
      log "run $i: no first window seen (no CONDUIT_TRACE_STARTUP line and no Hyprland map, or the app exited)"
    fi
    stop_app
    rm -f -- "$errfile"
    sleep 1
  done
  if [ -n "$samples" ]; then
    result "first_window_ms_median" "$(median <<<"${samples%$'\n'}")"
    result "first_window_ms_min" "$(sort -n <<<"${samples%$'\n'}" | head -n1)"
    result "first_window_ms_max" "$(sort -n <<<"${samples%$'\n'}" | tail -n1)"
  else
    result "first_window_ms_median" "n/a"
  fi
  result "first_window_runs" "$((RUNS - failures))/$RUNS"
  [ -n "$method" ] && result "first_window_method" "$method"
}

# ------------------------------------------------------------------ idle

proc_field() { awk -v k="$2:" '$1 == k { print $2; exit }' "/proc/$1/status" 2>/dev/null; }

# utime + stime in clock ticks (fields 14 and 15, counted after the ")" that ends comm).
proc_ticks() {
  local stat; stat="$(cat "/proc/$1/stat" 2>/dev/null)" || return 1
  stat="${stat##*) }"
  awk '{ print $12 + $13 }' <<<"$stat"
}

cmd_idle() {
  need_display; need_not_running
  log "idle: settle ${SETTLE_SECS}s, then ${IDLE_SECS}s CPU window"
  local errfile="$WORK/stderr-idle" t0 hz a b
  t0="$(now_ns)"
  start_app "$errfile"
  wait_first_window "$errfile" "$t0" 20 >/dev/null || log "no first window seen; sampling anyway"
  rm -f -- "$errfile"
  sleep "$SETTLE_SECS"
  kill -0 "$APP_PID" 2>/dev/null || die "the app exited during settle"
  hz="$(getconf CLK_TCK)"
  a="$(proc_ticks "$APP_PID")" || die "cannot read /proc/$APP_PID/stat"
  sleep "$IDLE_SECS"
  b="$(proc_ticks "$APP_PID")" || die "the app exited during the idle window"
  result "idle_cpu_percent" "$(awk -v d=$((b - a)) -v hz="$hz" -v s="$IDLE_SECS" 'BEGIN { printf "%.2f", d * 100 / hz / s }')"
  result "vm_rss_kib" "$(proc_field "$APP_PID" VmRSS)"
  result "vm_hwm_kib" "$(proc_field "$APP_PID" VmHWM)"
  # VmRSS alone misleads on swap/zram systems: an idle window's anonymous pages get swapped out.
  result "rss_anon_kib" "$(proc_field "$APP_PID" RssAnon)"
  result "rss_file_kib" "$(proc_field "$APP_PID" RssFile)"
  result "vm_swap_kib" "$(proc_field "$APP_PID" VmSwap)"
  result "threads" "$(proc_field "$APP_PID" Threads)"
  stop_app
}

# ------------------------------------------------------------------ record

record() {
  local out="$ROOT/docs/perf/linux-$(date +%Y-%m-%d).md" r session kernel cpu
  mkdir -p "$ROOT/docs/perf"
  session="${XDG_SESSION_TYPE:-unknown}/${XDG_CURRENT_DESKTOP:-unknown}"
  kernel="$(uname -r)"
  cpu="$(awk -F': ' '/^model name/ { print $2; exit }' /proc/cpuinfo 2>/dev/null || echo unknown)"
  [ -f "$out" ] || printf '# Linux perf probes, %s\n\nRelease build, no phone, `linux/scripts/probes/perf-linux.sh`.\n' "$(date +%Y-%m-%d)" >"$out"
  {
    printf '\n## %s %s%s\n\n' "$(date +%H:%M:%S)" "$CMD" "${LABEL:+ ($LABEL)}"
    printf -- '- kernel %s, session %s, CPU %s\n' "$kernel" "$session" "$cpu"
    printf -- '- runs %s, settle %ss, idle window %ss, profile %s\n\n' "$RUNS" "$SETTLE_SECS" "$IDLE_SECS" \
      "$([ "$REAL_PROFILE" = 1 ] && echo real || echo throwaway)"
    printf '| Metric | Value |\n|---|---|\n'
    for r in "${RESULTS[@]}"; do printf '| %s | %s |\n' "${r%%$'\t'*}" "${r#*$'\t'}"; done
  } >>"$out"
  log "recorded to ${out#"$ROOT"/}"
}

case "$CMD" in
  sizes) cmd_sizes ;;
  startup) cmd_startup ;;
  idle) cmd_idle ;;
  all) cmd_sizes; cmd_startup; cmd_idle ;;
esac

if [ "$RECORD" = 1 ] && [ "${#RESULTS[@]}" -gt 0 ]; then record; fi
