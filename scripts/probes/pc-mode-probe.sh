#!/usr/bin/env bash
# Conduit PC Mode / App Windows probe (Task 1): scrcpy 5.0.1 on Android 16 / OriginOS 6.
#
#   SERIAL=<usb serial> APP_B=<pkg> scripts/probes/pc-mode-probe.sh            automated P1-P3, P5-P8
#   SERIAL=<usb serial> APP_B=<pkg> MODE=extra scripts/probes/pc-mode-probe.sh  follow-up checks only
#   SERIAL=<usb serial> APP_B=<pkg> MODE=toggle scripts/probes/pc-mode-probe.sh freeform flags off->on (G1)
#   SERIAL=<usb serial> APP_B=<pkg> MODE=p4 scripts/probes/pc-mode-probe.sh    interactive P4 checks
#   SERIAL=<usb serial> APP_B=<pkg> MODE=ime scripts/probes/pc-mode-probe.sh       interactive soft-keyboard-off check
#   SERIAL=<usb serial> APP_B=<pkg> MODE=desktop scripts/probes/pc-mode-probe.sh   DesktopActivity as the PC Mode desktop (G7)
#   SERIAL=<usb serial> APP_B=<pkg> MODE=launcher scripts/probes/pc-mode-probe.sh  vivo launcher restarts per display config
#   SERIAL=127.0.0.1:<port> APP_B=<pkg> MODE=latency scripts/probes/pc-mode-probe.sh   bridge timings
#   SERIAL=<usb serial or 127.0.0.1:<port>> APP_B=<pkg> MODE=cp4 scripts/probes/pc-mode-probe.sh
#                         Checkpoint 4: Conduit's own poll, Quick Settings, tiling, App Window and
#                         screen-off commands, timed on that link
#
# Run with Conduit's PC Mode and App Windows stopped. The script waits for the phone to be unlocked.
# Phone changes, all restored on exit (also on Ctrl-C): the global settings in KEYS, media volume
# (back to its start value) and display 0 power (always powered back on).
# Visible side effects: scrcpy windows on the Mac; probe apps may stay open on the phone.
# Output holds package/activity names, task ids and bounds only. Screenshots are measured in
# memory and never written to disk. Filtered fixtures go to $OUT.
set -u

S="${SERIAL:?export SERIAL=<serial from adb devices -l>}"
A="${APP_A:-com.android.settings}"
B="${APP_B:-com.android.documentsui}"
MODE="${MODE:-full}"
OUT="${OUT:-$(mktemp -d -t conduit-probe-out)}"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
BUNDLED="$ROOT/macos/.build/scrcpy/scrcpy-conduit"
if [ -z "${SCRCPY:-}" ]; then
  if [ -x "$BUNDLED" ]; then SCRCPY="$BUNDLED"; else SCRCPY=scrcpy; fi
fi
case "$SCRCPY" in
  */*) if [ -z "${SCRCPY_SERVER_PATH:-}" ] && [ -f "$(dirname "$SCRCPY")/scrcpy-server" ]; then
         SCRCPY_SERVER_PATH="$(dirname "$SCRCPY")/scrcpy-server"; export SCRCPY_SERVER_PATH
       fi;;
esac

KEYS="enable_freeform_support force_desktop_mode_on_external_displays force_resizable_activities enable_non_resizable_multi_window"
TITLE="Conduit · Probe"
LOG="$(mktemp -t conduit-probe)"; LOG2="$(mktemp -t conduit-probe2)"
SP=""; SP2=""; VD=""; VD2=""; PWR_OFF=0; VOL0=""; NOTES=""; CA=""; CB=""; SF0=""; CHANGED=0

valid_pkg()  { printf '%s' "$1" | grep -Eq '^[A-Za-z][A-Za-z0-9_]*(\.[A-Za-z][A-Za-z0-9_]*)+$'; }
# No '$': the device shell would expand it.
valid_comp() { printf '%s' "$1" | grep -Eq '^[A-Za-z][A-Za-z0-9_]*(\.[A-Za-z][A-Za-z0-9_]*)+/[A-Za-z0-9_.]+$'; }
printf '%s' "$S" | grep -Eq '^[A-Za-z0-9._:-]{1,64}$' || { echo "bad SERIAL"; exit 2; }
{ valid_pkg "$A" && valid_pkg "$B"; } || { echo "APP_A and APP_B must be package names"; exit 2; }
mkdir -p "$OUT"

to()    { local secs=$1; shift; perl -e 'alarm shift @ARGV; exec @ARGV or exit 127' "$secs" "$@"; }
sh1()   { to "${T:-25}" adb -s "$S" shell "$@" | tr -d '\r'; }
wfd()   { to "${1:-30}" adb -s "$S" wait-for-device >/dev/null 2>&1; }
now()   { perl -MTime::HiRes=time -e 'printf "%d", time*1000'; }
isnum() { case "${1:-}" in ''|*[!0-9]*) return 1;; esac; }
hdr()   { printf '\n===== %s =====\n' "$*"; }
get()   { sh1 settings get global "$1"; }
# OriginOS 7 (Android 17) returns 0 from `settings put` without storing the value; fall back to
# the settings content provider and confirm by reading back. Args: namespace key value.
setv()  { sh1 settings put "$1" "$2" "$3" >/dev/null
          [ "$(sh1 settings get "$1" "$2" | tr -d '\r')" = "$3" ] && return 0
          sh1 content insert --uri "content://settings/$1" --bind "name:s:$2" --bind "value:s:$3" >/dev/null
          [ "$(sh1 settings get "$1" "$2" | tr -d '\r')" = "$3" ] || echo "  WARNING: $1 $2 did not take value $3"; }
put()   { CHANGED=1; setv global "$1" "$2"; }

[ "$(to 10 adb -s "$S" get-state 2>/dev/null)" = device ] || { echo "phone $S is not in adb 'device' state"; exit 2; }
# Hard rule 2 (audit F-33): only the paired phone. A USB serial must be a `usb:` + `model:` row; the
# only host:port allowed is Conduit's own 127.0.0.1 bridge; never Shizuku's :5555 or mDNS serials.
case "$S" in
  *:5555|*._adb-tls-connect._tcp*) echo "refusing serial $S (Shizuku / wireless-debugging)"; exit 2;;
  127.0.0.1:*) ;;
  *:*) echo "refusing host:port serial $S (use the USB serial or the 127.0.0.1 bridge)"; exit 2;;
  *) to 10 adb devices -l 2>/dev/null | awk -v s="$S" '$1 == s && $2 == "device" && / usb:/ && / model:/ { f = 1 } END { exit !f }' \
       || { echo "$S is not a USB phone row (usb: and model:) in adb devices -l"; exit 2; };;
esac
case "$(sh1 pm path com.conduit.companion)" in
  package:*) ;;
  *) echo "$S does not have the Conduit companion installed; not the paired phone"; exit 2;;
esac
O1=$(get enable_freeform_support); O2=$(get force_desktop_mode_on_external_displays)
O3=$(get force_resizable_activities); O4=$(get enable_non_resizable_multi_window)
O5=$(sh1 settings get secure show_ime_with_hard_keyboard); SECURE_CHANGED=0
for v in "$O1" "$O2" "$O3" "$O4" "$O5"; do
  case "$v" in null) ;; ''|*[!0-9]*) echo "unexpected settings value '$v'; not touching settings"; exit 2;; esac
done

restore1() { case "$2" in null) sh1 settings delete global "$1" >/dev/null;; *) setv global "$1" "$2";; esac; }
# Android 16 replaced `cmd display power-on` with `power-reset`; keep power-on for Android 15.
power_on0() { local o; o=$(sh1 cmd display power-reset 0 2>&1)
  case "$o" in *Unknown*|*nknown\ command*) sh1 cmd display power-on 0;; *) printf '%s' "$o";; esac; }
killp()    { if [ -n "$1" ]; then kill "$1" 2>/dev/null; wait "$1" 2>/dev/null; fi; }
stop_vd()  { killp "$SP";  SP="";  VD="";  sleep 1; }
stop_vd2() { killp "$SP2"; SP2=""; VD2=""; sleep 1; }
cleanup() {
  # A second Ctrl-C must not abort the restore (audit F-34).
  trap '' INT TERM; trap - EXIT
  stop_vd; stop_vd2
  wfd 30
  if [ "$PWR_OFF" = 1 ]; then power_on0 >/dev/null; PWR_OFF=0; fi
  if isnum "$VOL0"; then vol_restore; fi
  if [ "$SECURE_CHANGED" = 1 ]; then
    case "$O5" in null) sh1 settings delete secure show_ime_with_hard_keyboard >/dev/null;; *) setv secure show_ime_with_hard_keyboard "$O5";; esac
  fi
  if [ "$CHANGED" = 1 ]; then
    restore1 enable_freeform_support "$O1"; restore1 force_desktop_mode_on_external_displays "$O2"
    restore1 force_resizable_activities "$O3"; restore1 enable_non_resizable_multi_window "$O4"
  fi
  hdr "settings after restore (start values: $O1 $O2 $O3 $O4)"
  local k want got bad=0 i=1
  for k in $KEYS; do
    got=$(get "$k"); echo "$k=$got"
    eval "want=\$O$i"; i=$((i + 1))
    if [ "$CHANGED" = 1 ] && [ "$got" != "$want" ]; then
      bad=1
      case "$want" in
        null) echo "  RESTORE FAILED; run: adb -s $S shell settings delete global $k";;
        *) echo "  RESTORE FAILED; run: adb -s $S shell settings put global $k $want";;
      esac
    fi
  done
  if [ "$bad" = 0 ]; then rm -f "$ORIG"; else echo "  start values kept in $ORIG"; fi
  echo "secure show_ime_with_hard_keyboard=$(sh1 settings get secure show_ime_with_hard_keyboard) (start $O5)"
  if [ -n "$NOTES" ]; then hdr "P4 answers (paste these back)"; printf '%b' "$NOTES"; fi
  rm -f "$LOG" "$LOG2"; echo "fixtures in $OUT"
}
# Start values on disk before the first change, so an interrupted restore can still be repeated.
ORIG="$OUT/settings-start-values.txt"
printf 'serial=%s\nenable_freeform_support=%s\nforce_desktop_mode_on_external_displays=%s\nforce_resizable_activities=%s\nenable_non_resizable_multi_window=%s\nsecure.show_ime_with_hard_keyboard=%s\n' \
  "$S" "$O1" "$O2" "$O3" "$O4" "$O5" > "$ORIG"
trap cleanup EXIT; trap 'exit 130' INT TERM

locked() { sh1 dumpsys activity activities 2>/dev/null | grep -m1 -oE 'mKeyguardShowing=[a-z]+' | grep -q true; }
ensure_unlocked() {
  locked || return 0
  echo "The phone is locked. Waking its screen; unlock it to continue (waiting up to ${WAIT_UNLOCK:-300} s)."
  sh1 input keyevent KEYCODE_WAKEUP
  local i; for i in $(seq 1 $(( ${WAIT_UNLOCK:-300} / 3 ))); do sleep 3; locked || { echo "unlocked"; return 0; }; done
  echo "still locked; stopping before any change"; exit 3
}

waitvd() { local id="" i; for i in $(seq 1 60); do
    id=$(sed -nE 's/.*New display: .*\(id=([0-9]+)\).*/\1/p' "$1" | tail -1); [ -n "$id" ] && break
    kill -0 "$2" 2>/dev/null || break; sleep 0.25; done; echo "$id"; }
start_vd() { : >"$LOG"
  "$SCRCPY" -s "$S" --new-display="${VD_SPEC:-1920x1080/160}" --no-audio --no-clipboard-autosync \
    --window-title="$TITLE" ${@+"$@"} >"$LOG" 2>&1 &
  SP=$!; VD=$(waitvd "$LOG" "$SP"); echo "  scrcpy pid=$SP displayId=${VD:-NOT FOUND}"
  grep -m1 'New display' "$LOG" >>"$OUT/scrcpy-new-display.txt"; grep -v icon "$LOG" | grep -E 'ERROR|WARN' | head -5; }
start_vd2() { : >"$LOG2"
  "$SCRCPY" -s "$S" --new-display --no-audio --no-clipboard-autosync --window-title="$TITLE App" ${@+"$@"} >"$LOG2" 2>&1 &
  SP2=$!; VD2=$(waitvd "$LOG2" "$SP2"); echo "  app-window scrcpy pid=$SP2 displayId=${VD2:-NOT FOUND}"
  grep -v icon "$LOG2" | grep -E 'ERROR|WARN' | head -3; }
comp() { local raw c; raw=$(sh1 cmd package resolve-activity --brief -a android.intent.action.MAIN -c android.intent.category.LAUNCHER "$1")
  printf '%s\n' "$raw" >>"$OUT/resolve-activity.txt"; c=$(printf '%s\n' "$raw" | tail -1)
  if valid_comp "$c"; then echo "$c"; else echo NO_LAUNCHER; fi; }
launch() { local t0
  { valid_comp "$1" && isnum "$2"; } || { echo "  skip launch '$1' -> '$2'"; return 1; }
  t0=$(now); sh1 am start -W --display "$2" --windowingMode "${3:-5}" -n "$1" | grep -E 'Status|Warning|Error|LaunchState|TotalTime'
  echo "  am start $1 -> display $2 mode ${3:-5}: $(( $(now) - t0 )) ms"; }

# Task queries. `am stack list` gives root display, bounds and visibility; dumpsys gives windowing mode.
where() { sh1 am stack list | awk -v p=": $1/" '
  /^RootTask id=/ { d="?"; for (i=1;i<=NF;i++) if ($i ~ /^displayId=/) d=substr($i,11) }
  /taskId=/ && index($0,p) { t=$0; sub(/^ *taskId=/,"",t); sub(/:.*/,"",t); v="?"; b="?"
    if (match($0,/visible=[a-z]+/)) v=substr($0,RSTART+8,RLENGTH-8)
    if (match($0,/bounds=\[[0-9,-]+\]\[[0-9,-]+\]/)) b=substr($0,RSTART+7,RLENGTH-7)
    printf "task %s display %s visible %s bounds %s\n", t, d, v, b }'; }
taskon() { local id
  id=$(sh1 am stack list | awk -v p=": $1/" -v want="$2" '
    /^RootTask id=/ { d=""; for (i=1;i<=NF;i++) if ($i ~ /^displayId=/) d=substr($i,11) }
    /taskId=/ && d==want && index($0,p) { t=$0; sub(/^ *taskId=/,"",t); sub(/:.*/,"",t); print t; exit }')
  if [ -z "$id" ]; then
    id=$(sh1 dumpsys activity activities | awk -v p="$1" -v want="displayId=$2 " '
      /\* Task\{/ && index($0,want) && (index($0,":" p " ") || index($0,"I=" p "/")) {
        if (match($0,/#[0-9]+/)) { print substr($0,RSTART+1,RLENGTH-1); exit } }')
    [ -n "$id" ] && echo "  (task id for $1 came from the dumpsys fallback)" >&2
  fi
  echo "$id"; }
rootof() { sh1 am stack list | awk -v p=": $1/" -v want="$2" '
  /^RootTask id=/ { r=""; d=""; for (i=1;i<=NF;i++) { if ($i ~ /^id=/) r=substr($i,4); if ($i ~ /^displayId=/) d=substr($i,11) } }
  /taskId=/ && d==want && index($0,p) { print r; exit }'; }
toptask() { sh1 dumpsys activity activities | awk -v d="Display #$1 " '
  index($0,d)==1 { on=1; next } /^Display #/ { on=0 }
  on && /\* Task\{/ && (/ A=/ || / I=/) { l=$0; sub(/^ */,"",l); sub(/\{[0-9a-f]+ /,"{",l); print substr(l,1,150); exit }'; }
modeon() { sh1 dumpsys activity activities | awk -v d="Display #$1 " '
  index($0,d)==1 { on=1; next } /^Display #/ { on=0 }
  on && /\* Task\{/ && (/ A=/ || / I=/) { pk=""; m=""
    if (match($0,/ A=[0-9]+:[^ ]+/)) pk=substr($0,RSTART+3,RLENGTH-3); else if (match($0,/ I=[^ ]+/)) pk=substr($0,RSTART+3,RLENGTH-3)
    if (match($0,/mode=[a-z_]+/)) m=substr($0,RSTART,RLENGTH)
    print "    " pk " " m; if (++n>=5) exit }'; }
tasks() { local tag="${1:-}"
  hdr "am stack list $tag"
  sh1 am stack list | grep -E '^RootTask|taskId=' | head -40 | tee -a "$OUT/stack-list$tag.txt"
  hdr "dumpsys activity activities (filtered) $tag"
  sh1 dumpsys activity activities 2>/dev/null | grep -E '^Display #|\* Task\{|mLastNonFullscreenBounds=|mBounds=Rect|floatingWindowArgs=' \
    | grep -vE 'Config|configuration' | cut -c1-240 | head -60 | tee -a "$OUT/dumpsys-activities$tag.txt"; }

timing_baseline() { local t0 t1 i
  t0=$(now); t1=$(now); echo "  timer overhead: $(( t1 - t0 )) ms"
  printf '  5x adb shell true (ms):'; for i in 1 2 3 4 5; do t0=$(now); sh1 true; printf ' %s' "$(( $(now) - t0 ))"; done; echo; }
resize_test() { local tag=$1 TA TB t0 i
  TA=$(taskon "$A" "$VD"); TB=$(taskon "$B" "$VD")
  if ! isnum "$TA" || ! isnum "$TB"; then echo "  task ids on display $VD not found (A='$TA' B='$TB')"; return; fi
  hdr "P3 resize: #$TA left half, #$TB right half"
  t0=$(now); sh1 am task resize "$TA" 0 0 960 1080;    echo "  A round trip: $(( $(now) - t0 )) ms"
  t0=$(now); sh1 am task resize "$TB" 960 0 1920 1080; echo "  B round trip: $(( $(now) - t0 )) ms"
  sleep 0.5; echo "  A: $(where "$A" | tr '\n' ';')"; echo "  B: $(where "$B" | tr '\n' ';')"
  hdr "P3 batched 60/40 in one adb shell call"
  t0=$(now); sh1 "am task resize $TA 0 0 1152 1080; am task resize $TB 1152 0 1920 1080"
  echo "  both in one call: $(( $(now) - t0 )) ms"
  sleep 0.5; echo "  A: $(where "$A" | tr '\n' ';')"; echo "  B: $(where "$B" | tr '\n' ';')"
  sh1 "a=\$(date +%s%N); am task resize $TA 0 0 960 1080; b=\$(date +%s%N); cmd activity task resize $TB 960 0 1920 1080; c=\$(date +%s%N); echo \"  on-device cost: am \$(( (b-a)/1000000 )) ms, cmd activity \$(( (c-b)/1000000 )) ms\""
  printf '  5 single round trips (ms):'
  for i in 1 2 3 4 5; do t0=$(now); sh1 am task resize "$TA" 0 0 960 1080 >/dev/null; printf ' %s' "$(( $(now) - t0 ))"; done; echo
  tasks "-$tag-resized"
  hdr "P3b per-task resizeable override, then resize"
  sh1 "am task resizeable $TA 2; am task resizeable $TB 2; am task resize $TA 0 0 960 1080; am task resize $TB 960 0 1920 1080"
  sleep 0.5; echo "  A: $(where "$A" | tr '\n' ';')"; echo "  B: $(where "$B" | tr '\n' ';')"; }
focus_close_test() { local RB t0
  hdr "P3c focus A by relaunching its launcher activity on display $VD"
  echo "  top before: $(toptask "$VD")"
  t0=$(now); sh1 am start --display "$VD" -n "$CA" >/dev/null; echo "  focus round trip: $(( $(now) - t0 )) ms"
  sleep 0.7; echo "  top after:  $(toptask "$VD")"
  hdr "P3d close B with am stack remove"
  RB=$(rootof "$B" "$VD"); echo "  B root task on display $VD: ${RB:-not found}"
  if isnum "$RB"; then
    t0=$(now); sh1 am stack remove "$RB"; echo "  close round trip: $(( $(now) - t0 )) ms"
    sleep 0.7; echo "  B tasks left: $(where "$B" | tr '\n' ';')"
  fi; }
navkey() { local k=$1 name=$2 d0a d0b vda vdb t0 ms
  d0a=$(toptask 0); vda=$(toptask "$VD")
  t0=$(now); sh1 input -d "$VD" keyevent "$k"; ms=$(( $(now) - t0 )); sleep 1.2
  d0b=$(toptask 0); vdb=$(toptask "$VD")
  echo "  $name (keyevent $k): ${ms} ms"
  echo "    display $VD top: $vda"
  echo "                  -> $vdb"
  if [ "$d0a" = "$d0b" ]; then echo "    display 0 unchanged"
  else echo "    LEAKED to display 0: $d0a -> $d0b"; [ "$k" = 187 ] && sh1 input -d 0 keyevent 4; fi; }
sfids() { sh1 dumpsys SurfaceFlinger --display-id | sed -nE 's/^Display ([0-9]+).*/\1/p'; }
shot() { local t0 res; t0=$(now)
  res=$(to 15 adb -s "$S" exec-out screencap -d "$1" -p 2>&1 | perl -e '
    binmode STDIN; local $/; my $d = <STDIN>; $d = "" unless defined $d;
    if (substr($d,0,8) eq "\x89PNG\r\n\x1a\n") { printf "%d bytes, PNG %dx%d", length($d), unpack("N",substr($d,16,4)), unpack("N",substr($d,20,4)) }
    else { (my $t = substr($d,0,160)) =~ s/[^\x20-\x7e]+/ /g; printf "%d bytes, not a PNG: %s", length($d), $t }')
  echo "  screencap -d $1: $(( $(now) - t0 )) ms, $res"; }
shot_test() { local id; shot "$VD"
  for id in $(sfids); do case " $SF0 " in *" $id "*) ;; *) echo "  new SurfaceFlinger display id $id"; shot "$id";; esac; done; }
vol_get() { sh1 cmd media_session volume --stream 3 --get 2>/dev/null | sed -nE 's/.*volume is ([0-9]+) in range.*/\1/p' | tail -1; }
# `--set` can be ignored (e.g. on a Bluetooth A2DP route); volume keys step the active route.
vol_restore() { local i cur
  sh1 cmd media_session volume --stream 3 --set "$VOL0" >/dev/null
  for i in $(seq 1 20); do cur=$(vol_get); isnum "$cur" || return
    [ "$cur" = "$VOL0" ] && return
    if [ "$cur" -gt "$VOL0" ]; then sh1 input keyevent 25; else sh1 input keyevent 24; fi; sleep 0.4; done; }
vol_test() { local out v t0 lower
  out=$(sh1 cmd media_session volume --stream 3 --get 2>&1); printf '%s\n' "$out" >>"$OUT/volume-get.txt"; echo "  $(printf '%s' "$out" | tail -1)"
  v=$(printf '%s' "$out" | sed -nE 's/.*volume is ([0-9]+) in range.*/\1/p' | tail -1)
  isnum "$v" || { echo "  volume --get unsupported"; return; }; VOL0=$v
  echo "  route: $(sh1 dumpsys audio 2>/dev/null | grep -A8 -E '^- STREAM_MUSIC:' | grep -m1 'Devices:' | sed 's/^ *//')"
  lower=$(( v > 0 ? v - 1 : 1 ))
  t0=$(now); sh1 cmd media_session volume --stream 3 --set "$lower" >/dev/null; echo "  --set $lower: $(( $(now) - t0 )) ms"
  sleep 0.5; echo "  after --set: $(vol_get)"
  vol_restore
  t0=$(now); sh1 input keyevent 25; echo "  VOLUME_DOWN key: $(( $(now) - t0 )) ms"; sleep 0.5; echo "  after key: $(vol_get)"
  vol_restore; echo "  restored: $(vol_get) (start $VOL0)"; }
pstate() { local s
  s=$(sh1 "dumpsys power | grep -m1 -oE 'mWakefulness=[A-Za-z]+'; dumpsys activity activities | grep -m1 -oE 'mKeyguardShowing=[a-z]+'; dumpsys SurfaceFlinger | grep -oiE 'powerMode=[A-Za-z_]+' | head -2; echo adbd=\$(pidof adbd)" 2>/dev/null | tr '\n' ' ')
  echo "${s:-adb unavailable}"; }
power_test() { local t0 s el=0 st=""
  hdr "P8b cmd display power-off 0 with the virtual display running (watch for sleep, lock, adbd restart)"
  echo "  before:  $(pstate)"
  PWR_OFF=1; t0=$(now); sh1 cmd display power-off 0; echo "  power-off: $(( $(now) - t0 )) ms"
  for s in 2 4 6 8; do sleep "$s"; el=$(( el + s )); st=$(to 5 adb -s "$S" get-state 2>&1 | tr -d '\r')
    echo "  +${el}s:   adb=$st $(pstate)"; done
  shot_test
  if kill -0 "$SP" 2>/dev/null; then echo "  scrcpy still running"; else echo "  scrcpy EXITED: $(grep ERROR "$LOG" | tail -2)"; fi
  [ "$st" = device ] || { echo "  adb dropped; waiting for the phone"; wfd 30; }
  t0=$(now); power_on0; PWR_OFF=0; echo "  power-reset: $(( $(now) - t0 )) ms"; sleep 1.5
  echo "  after:   $(pstate)"; }
screen_off_fallback_test() { local s el=0
  hdr "P8c fallback: scrcpy --turn-screen-off with a new display"
  echo "  before:  $(pstate)"
  PWR_OFF=1; start_vd --turn-screen-off --start-app="$A"
  if isnum "$VD"; then
    for s in 3 5 7; do sleep "$s"; el=$(( el + s ))
      echo "  +${el}s:  adb=$(to 5 adb -s "$S" get-state 2>&1 | tr -d '\r') $(pstate)"; done
    grep -iE 'display turned|power|ERROR' "$LOG" | head -4
  fi
  stop_vd; sleep 1.5; echo "  after scrcpy exit (expect power restored): $(pstate)"
  case "$(pstate)" in *powerMode=Off*) echo "  display 0 still off; powering on"; power_on0;; esac
  PWR_OFF=0; }

scenario() { local tag=$1 label=$2; shift 2
  hdr "SCENARIO $tag: $label"; start_vd ${@+"$@"}; isnum "$VD" || { stop_vd; return; }
  CA=$(comp "$A"); CB=$(comp "$B"); echo "  A=$CA  B=$CB"
  case "$CA$CB" in *NO_LAUNCHER*) echo "  set APP_A/APP_B to apps with a launcher icon"; stop_vd; return;; esac
  hdr "P2 launch A and B onto display $VD (freeform)"
  launch "$CA" "$VD"; launch "$CB" "$VD"; sleep 1.5
  echo "  A: $(where "$A" | tr '\n' ';')"; echo "  B: $(where "$B" | tr '\n' ';')"
  echo "  modes on display $VD:"; modeon "$VD"
  tasks "-$tag"; resize_test "$tag"; focus_close_test
  hdr "P6 navigation keys on display $VD"; navkey 3 HOME; navkey 187 RECENTS; navkey 4 BACK
  hdr "P7 screencap of display $VD"; shot_test
  if [ -n "${PAUSE:-}" ]; then read -r -p "  Look at the scrcpy window, then press Enter " _ </dev/tty; fi
  stop_vd; }
enc() { : >"$LOG"
  "$SCRCPY" -s "$S" --new-display="$1" --video-codec="$2" --no-downsize-on-error --no-audio --no-clipboard-autosync \
    --window-title="$TITLE" --start-app="$A" >"$LOG" 2>&1 &
  SP=$!; sleep 7
  if kill -0 "$SP" 2>/dev/null; then echo "  $1 $2: running, $(grep -v icon "$LOG" | grep -c ERROR) errors"; else echo "  $1 $2: EXITED"; fi
  grep -v icon "$LOG" | grep -iE 'error|encoder|codec' | head -3; stop_vd; }

# Raw screencap (16-byte header + RGBA) sampled in memory: proves the capture has real content.
rawstats() { to 15 adb -s "$S" exec-out screencap -d "$1" 2>/dev/null | perl -e '
  binmode STDIN; local $/; my $d = <STDIN>; $d = "" unless defined $d;
  if (length($d) < 16) { print "no data"; exit }
  my ($w,$h,$f) = unpack("VVV", substr($d,0,12)); my $off = length($d) - $w*$h*4;
  if ($w < 1 || $h < 1 || $off < 12) { (my $t = substr($d,0,120)) =~ s/[^\x20-\x7e]+/ /g; print "not raw RGBA: $t"; exit }
  my (%c, $sum, $n); for (my $i = 0; $i < $w*$h; $i += 997) { my ($r,$g,$b) = unpack("CCC", substr($d,$off+$i*4,3));
    $c{"$r,$g,$b"}++; $sum += 0.2126*$r + 0.7152*$g + 0.0722*$b; $n++ }
  printf "%dx%d format %d, %d sampled colors, mean luma %.0f", $w, $h, $f, scalar(keys %c), $sum/$n'; }
# SurfaceFlinger id of a logical display, matched on layerStack (screencap -d wants the SF id).
sfid_for() { sh1 "dumpsys SurfaceFlinger | grep -E '^Display [0-9]+ \\(|layerFilter='" | awk -v want="$1" '
  /^Display [0-9]+ \(/ { id=$2 } /layerFilter=/ { l=$0; sub(/.*layerStack=/,"",l); sub(/[^0-9].*/,"",l); if (l==want && id!="") { print id; exit } }'; }
# G1: do the two flags apply live (no reboot), and does a display created earlier pick them up?
p1_toggle_test() { local id
  hdr "P1c flags off: launch on a new display"
  put enable_freeform_support 0; put force_desktop_mode_on_external_displays 0; sleep 1
  start_vd; if isnum "$VD"; then echo "  $(sh1 cmd window get-display-windowing-mode -d "$VD")"
    launch "$(comp "$A")" "$VD"; sleep 1; modeon "$VD"; echo "  A: $(where "$A" | tr '\n' ';')"
    hdr "P1d flags turned on while that display exists"
    put enable_freeform_support 1; put force_desktop_mode_on_external_displays 1; sleep 1.5
    echo "  $(sh1 cmd window get-display-windowing-mode -d "$VD")"
    launch "$(comp "$B")" "$VD"; sleep 1; modeon "$VD"
  fi; stop_vd
  hdr "P1e flags on (no reboot): launch on a display created after the change"
  start_vd; if isnum "$VD"; then echo "  $(sh1 cmd window get-display-windowing-mode -d "$VD")"
    launch "$(comp "$A")" "$VD"; sleep 1; modeon "$VD"; echo "  A: $(where "$A" | tr '\n' ';')"
  fi; stop_vd
  hdr "P1f per-display freeform: enable_freeform_support only, then set-display-windowing-mode 5"
  put enable_freeform_support 1; put force_desktop_mode_on_external_displays 0; sleep 1
  start_vd; if isnum "$VD"; then echo "  $(sh1 cmd window get-display-windowing-mode -d "$VD")"
    sh1 cmd window set-display-windowing-mode -d "$VD" 5; echo "  after set: $(sh1 cmd window get-display-windowing-mode -d "$VD")"
    launch "$(comp "$A")" "$VD"; launch "$(comp "$B")" "$VD"; sleep 1; modeon "$VD"
    echo "  A: $(where "$A" | tr '\n' ';')"; echo "  B: $(where "$B" | tr '\n' ';')"
    id=$(taskon "$A" "$VD"); isnum "$id" && { sh1 cmd activity task resize "$id" 0 0 960 1080; sleep 0.5; echo "  A after resize: $(where "$A" | tr '\n' ';')"; }
  fi; stop_vd
  hdr "P1g per-display freeform with enable_freeform_support=0"
  put enable_freeform_support 0; sleep 1
  start_vd; if isnum "$VD"; then sh1 cmd window set-display-windowing-mode -d "$VD" 5
    echo "  after set: $(sh1 cmd window get-display-windowing-mode -d "$VD")"
    launch "$(comp "$A")" "$VD"; sleep 1; modeon "$VD"
  fi; stop_vd
  restore1 enable_freeform_support "$O1"; restore1 force_desktop_mode_on_external_displays "$O2"; sleep 1; }
# G7: can Conduit's DesktopActivity act as the PC Mode desktop on a freeform display?
DESK=com.conduit.companion/.DesktopActivity
desk_line() { sh1 dumpsys activity activities | awk -v d="Display #$1 " '
  index($0,d)==1 { on=1; next } /^Display #/ { on=0 }
  on && /\* Task\{/ { n++; if (index($0,"com.conduit.companion.desktop")) { l=$0; sub(/^ */,"",l); sub(/\{[0-9a-f]+ /,"{",l)
    sub(/ U=0 rootTask.*/,"",l); printf "z#%d %s\n", n, substr(l,1,130) } }'; }
desk_case() { local label=$1 sfid; shift
  hdr "P6c $label"; start_vd ${@+"$@"}; isnum "$VD" || { stop_vd; return; }
  sh1 cmd window set-display-windowing-mode -d "$VD" 5 >/dev/null; sleep 1.5
  sfid=$(sfid_for "$VD"); isnum "$sfid" && echo "  before desktop: $(rawstats "$sfid")"
  if [ -n "${DESK_ARGS+x}" ]; then
    sh1 am start -W --display "$VD" $DESK_ARGS -n "$DESK" | grep -E 'Status|Error|Warning'; sleep 1.5
  fi
  echo "  desktop task: $(desk_line "$VD" | tr '\n' ';')"
  isnum "$sfid" && echo "  with desktop:   $(rawstats "$sfid")"
  launch "$(comp "$A")" "$VD" >/dev/null; sleep 1.2
  echo "  after launching A: top=$(toptask "$VD" | cut -c1-70)"; echo "    desktop: $(desk_line "$VD" | tr '\n' ';')"
  echo "    A: $(where "$A" | grep "display $VD" | tr '\n' ';')"
  sh1 am start --display "$VD" -n "$DESK" >/dev/null; sleep 1.2
  echo "  Home = relaunch desktop: top=$(toptask "$VD" | cut -c1-70)"; echo "    A: $(where "$A" | grep "display $VD" | tr '\n' ';')"
  sh1 input -d "$VD" keyevent 3; sleep 1.2
  echo "  keyevent HOME: top=$(toptask "$VD" | cut -c1-70)"; echo "    desktop: $(desk_line "$VD" | tr '\n' ';')"
  stop_vd; }
desktop_test() {
  [ "$O1" = 1 ] || put enable_freeform_support 1; sleep 1
  DESK_ARGS=""            desk_case "plain am start --display"
  DESK_ARGS="--activityType 2" desk_case "am start --activityType 2 (home)"
  DESK_ARGS="--windowingMode 1" desk_case "am start --windowingMode 1"
  unset DESK_ARGS;        desk_case "scrcpy --start-app=com.conduit.companion (current PC Mode path)" --start-app=com.conduit.companion
  restore1 enable_freeform_support "$O1"; }
# G5 follow-up: does show_ime_with_hard_keyboard=0 hide the soft keyboard and keep uhid typing?
ime_state() { sh1 "dumpsys input_method | grep -m4 -oE '(mInputShown|mCurTokenDisplayId|mImeWindowVis|isInputViewShown)=[^ ,}]+' | tr '\n' ' '"; }
ime_checks() { local id note
  [ "$O5" = 0 ] || { SECURE_CHANGED=1; setv secure show_ime_with_hard_keyboard 0; }
  echo "  secure show_ime_with_hard_keyboard=$(sh1 settings get secure show_ime_with_hard_keyboard)"
  [ "$O1" = 1 ] || put enable_freeform_support 1; sleep 1
  for v in "K6|5|PC Mode display (freeform)" "K7|1|App Window display (fullscreen)"; do
    IFS='|' read -r id PM note <<EOF
$v
EOF
    p4run "$id" "$note, uhid keyboard, IME local, soft keyboard off: click the Settings search field and type" \
      --keyboard=uhid --display-ime-policy=local --start-app="$A" || continue
    ask "$id" "Soft keyboard shown where (none / virtual display / phone)?"
    NOTES="${NOTES}$id | ime state: $(ime_state)\n"
    ask "$id" "Typed text arrived (y/n)?"; stop_vd
  done
  PM=""; restore1 enable_freeform_support "$O1"; }
# G1/G5 follow-up (Checkpoint 2): how often vivo's launcher restarts while a virtual display
# exists. Decorated displays (forced by force_desktop_mode_on_external_displays=1) above 1080p put
# vivo's SecondaryDisplayLauncher in a crash loop, which breaks gesture navigation on the phone.
launcher_check() { local spec run pids L P i
  for run in "decorated|1|" "no decorations, force desktop off|0|--no-vd-system-decorations"; do
    IFS='|' read -r label fd flags <<EOF
$run
EOF
    put force_desktop_mode_on_external_displays "$fd"; sleep 1
    for spec in 1920x1080/160 2880x1632/320 2560x1504/240; do
      pids=$(sh1 pidof com.android.launcher3)
      L="$(mktemp -t vd)"; "$SCRCPY" -s "$S" --new-display="$spec" --no-audio --no-clipboard-autosync --window-title="$TITLE" $flags >"$L" 2>&1 &
      P=$!; SP=$P; for i in 1 2 3 4 5 6; do sleep 1; pids="$pids $(sh1 pidof com.android.launcher3)"; done
      killp "$P"; SP=""; rm -f "$L"; sleep 2
      echo "  $label $spec: launcher pids $(printf '%s\n' $pids | awk '!s[$0]++' | tr '\n' ' ')"
    done
  done
  restore1 force_desktop_mode_on_external_displays "$O2"; sleep 1; }
extra_checks() {
  put enable_freeform_support 1; put force_desktop_mode_on_external_displays 1; sleep 1
  hdr "P7b map logical display -> SurfaceFlinger id, raw capture content"
  start_vd; if isnum "$VD"; then
    launch "$(comp "$A")" "$VD"; sleep 1.5
    sh1 dumpsys SurfaceFlinger --displays | grep -E '^Display [0-9]+|layerStack=|name=' | cut -c1-200 | head -12 | tee -a "$OUT/sf-displays.txt"
    local id; id=$(sfid_for "$VD"); echo "  display $VD -> SurfaceFlinger id ${id:-not found by layerStack}"
    if isnum "$id"; then shot "$id"; echo "  raw: $(rawstats "$id")"; fi
    hdr "P6b BACK and HOME with an app focused on display $VD"
    launch "$(comp "$B")" "$VD"; sleep 1.2; echo "  top: $(toptask "$VD")"
    local d0a; d0a=$(toptask 0)
    sh1 input -d "$VD" keyevent 4; sleep 1.2; echo "  after BACK, B: $(where "$B" | tr '\n' ';')"; echo "  top: $(toptask "$VD")"
    sh1 input -d "$VD" keyevent 3; sleep 1.2; echo "  after HOME, A: $(where "$A" | tr '\n' ';')"; echo "  top: $(toptask "$VD")"
    if [ "$d0a" = "$(toptask 0)" ]; then echo "  display 0 unchanged"; else echo "  LEAKED to display 0"; fi
    echo "  PC Mode display windowing mode: $(sh1 cmd window get-display-windowing-mode -d "$VD")"
  fi; stop_vd
  hdr "P2d App Window display: cmd window set-display-windowing-mode 1 before launching"
  start_vd2; if isnum "$VD2"; then
    echo "  before: $(sh1 cmd window get-display-windowing-mode -d "$VD2")"
    sh1 cmd window set-display-windowing-mode -d "$VD2" 1
    echo "  after set: $(sh1 cmd window get-display-windowing-mode -d "$VD2")"
    launch "$(comp "$B")" "$VD2" 1; sleep 1.5; modeon "$VD2"; echo "  B: $(where "$B" | tr '\n' ';')"
  fi; stop_vd2
  hdr "P2e App Window display: --start-app first, then set-display-windowing-mode 1"
  start_vd2 --start-app="$A"; if isnum "$VD2"; then sleep 2; modeon "$VD2"
    sh1 cmd window set-display-windowing-mode -d "$VD2" 1; sleep 1; echo "  after set:"; modeon "$VD2"
    echo "  A: $(where "$A" | tr '\n' ';')"
  fi; stop_vd2
  hdr "P5b encoder ceiling, finer"
  enc 3024x1964/320 h265; enc 3456x2160/320 h265; enc 3840x2160/320 h265; enc 3456x2234/320 h264
  restore1 enable_freeform_support "$O1"; restore1 force_desktop_mode_on_external_displays "$O2"; }

# Checkpoint 4: the exact commands Conduit sends (PhoneShellCommand, PhoneSystemCommand), timed on
# this link. Run it once over USB and once over the Wi-Fi bridge (SERIAL=127.0.0.1:<port>).
cp4_snapshot() { sh1 "cmd activity stack list | grep -E '^RootTask |^ +taskId='; echo @@CONDUIT-TASK-MODES@@; dumpsys activity activities | grep -E '^Display #|^ {2,4}[*] Task[{]'"; }
cp4_qs_read() { sh1 "settings list global | grep -E '^(wifi_on|mobile_data|bluetooth_on|airplane_mode_on|mode_ringer|zen_mode)='; echo location=\$(cmd location is-location-enabled)"; }
bounds_of() { sh1 am stack list | awk -v id="taskId=$1:" '$1 == id { if (match($0,/bounds=\[[0-9,-]+\]\[[0-9,-]+\]/)) print substr($0,RSTART+7,RLENGTH-7) }'; }
cp4_checks() { local i t0 ms TA TB L0 want n
  hdr "CP4 link $S: $(case "$S" in 127.0.0.1:*) echo "Wi-Fi bridge";; *) echo USB;; esac)"; timing_baseline
  printf '  PC Mode poll (task snapshot) x5 (ms):'
  for i in 1 2 3 4 5; do t0=$(now); cp4_snapshot >/dev/null; printf ' %s' "$(( $(now) - t0 ))"; done; echo
  echo "  snapshot size: $(cp4_snapshot | wc -c | tr -d ' ') bytes"
  printf '  Quick Settings read-back x5 (ms):'
  for i in 1 2 3 4 5; do t0=$(now); cp4_qs_read >/dev/null; printf ' %s' "$(( $(now) - t0 ))"; done; echo
  echo "  read-back: $(cp4_qs_read | tr '\n' ' ')"
  [ "$O1" = 1 ] || put enable_freeform_support 1; sleep 1
  hdr "CP4 tiling: batched cmd activity task resize until am stack list shows the new bounds"
  # Like PC Mode: forced desktop decorations off for the session (CP2-1), so vivo's launcher does
  # not restart when the 1920x1080 display appears.
  [ "$O2" = 0 ] || put force_desktop_mode_on_external_displays 0; sleep 1
  start_vd --no-vd-system-decorations; if isnum "$VD"; then
    sh1 cmd window set-display-windowing-mode -d "$VD" 5
    launch "$(comp "$A")" "$VD" >/dev/null; launch "$(comp "$B")" "$VD" >/dev/null; sleep 1.5
    TA=$(taskon "$A" "$VD"); TB=$(taskon "$B" "$VD")
    if isnum "$TA" && isnum "$TB"; then
      for i in 1 2 3 4 5; do
        if [ $(( i % 2 )) = 1 ]; then want="[0,0][960,1080]"; set -- 0 0 960 1080 960 0 1920 1080
        else want="[0,0][1152,1080]"; set -- 0 0 1152 1080 1152 0 1920 1080; fi
        t0=$(now); sh1 "cmd activity task resize $TA $1 $2 $3 $4; cmd activity task resize $TB $5 $6 $7 $8" >/dev/null
        ms=$(( $(now) - t0 )); n=0
        while [ "$(bounds_of "$TA")" != "$want" ] && [ $n -lt 20 ]; do n=$(( n + 1 )); done
        echo "  layout $i: call ${ms} ms, bounds read back after $(( $(now) - t0 )) ms ($(( n + 1 )) polls) -> $(bounds_of "$TA")"
      done
    else echo "  task ids on display $VD not found (A='$TA' B='$TB')"; fi
    # Keep Phone Screen Off runs while the PC Mode display is up. A power-off sent within a few
    # seconds of a power-reset or of a display closing did not always hold on the V2437.
    hdr "CP4 Keep Phone Screen Off with the display running: power-off 0, then power-reset 0"
    sleep 10; echo "  before: $(pstate)"
    PWR_OFF=1; t0=$(now); sh1 cmd display power-off 0; echo "  power-off: $(( $(now) - t0 )) ms"
    sleep 3; echo "  +3s: adb=$(to 5 adb -s "$S" get-state 2>&1 | tr -d '\r') $(pstate)"
    t0=$(now); power_on0 >/dev/null; PWR_OFF=0; echo "  power-reset: $(( $(now) - t0 )) ms"
    sleep 1; echo "  after: $(pstate)"
  fi; stop_vd
  restore1 force_desktop_mode_on_external_displays "$O2"; sleep 1
  hdr "CP4 App Window: G5 flags, set-display-windowing-mode 1 as soon as the display appears"
  L0=$(sh1 pidof com.android.launcher3)
  t0=$(now); start_vd2 --keyboard=uhid --mouse=sdk --mouse-bind=++++:bhsn --display-ime-policy=local --start-app="$A"
  if isnum "$VD2"; then
    echo "  display line after $(( $(now) - t0 )) ms"
    t0=$(now); sh1 cmd window set-display-windowing-mode -d "$VD2" 1; ms=$(( $(now) - t0 ))
    t0=$(now); local back; back=$(sh1 cmd window get-display-windowing-mode -d "$VD2")
    echo "  set mode 1: ${ms} ms; read back $(( $(now) - t0 )) ms: $back"
    sleep 1.5; echo "  A: $(where "$A" | tr '\n' ';')"
  fi; stop_vd2
  echo "  launcher pid $L0 -> $(sh1 pidof com.android.launcher3)"; }

ask() { local a; printf '    %s ' "$2"; read -r a </dev/tty; NOTES="${NOTES}$1 | $2 $a\n"; }
# PM=5 (PC Mode) or PM=1 (App Window) sets the display windowing mode right after it appears.
p4run() { local id=$1 note=$2; shift 2; hdr "$id: $note"; start_vd ${@+"$@"}; isnum "$VD" || { stop_vd; return 1; }
  if [ -n "${PM:-}" ]; then echo "  $(sh1 cmd window set-display-windowing-mode -d "$VD" "$PM"; sh1 cmd window get-display-windowing-mode -d "$VD")"; fi
  echo "  The '$TITLE' window is open. Try it, then answer here."; }
p4_checks() { local v id note flags
  # Planned config: enable_freeform_support=1, force_desktop_mode_on_external_displays left as found,
  # PC Mode display set to freeform (5), App Window displays set to fullscreen (1).
  [ "$O1" = 1 ] || put enable_freeform_support 1; sleep 1; PM=5
  for v in "K1|uhid keyboard, default IME policy|--keyboard=uhid" \
           "K2|uhid keyboard, IME local|--keyboard=uhid --display-ime-policy=local" \
           "K3|uhid keyboard, IME hide|--keyboard=uhid --display-ime-policy=hide" \
           "K4|sdk keyboard, IME local|--keyboard=sdk --display-ime-policy=local"; do
    IFS='|' read -r id note flags <<EOF
$v
EOF
    p4run "$id" "$note: click the Settings search field and type" $flags --start-app="$A" || continue
    ask "$id" "Soft keyboard shown where (none / virtual display / phone)?"
    ask "$id" "Typed text arrived (y/n)?"; stop_vd
  done
  for v in "M1|sdk mouse, right-click forwarded|--mouse=sdk --mouse-bind=++++:bhsn" \
           "M2|uhid mouse (left Option releases the pointer)|--mouse=uhid"; do
    IFS='|' read -r id note flags <<EOF
$v
EOF
    p4run "$id" "$note: right-click a file, scroll a list" $flags --start-app="$B" || continue
    ask "$id" "Right-click opened a context menu (y/n)?"; ask "$id" "Scrolling worked (y/n)?"
    ask "$id" "Pointer captured inside the window (y/n)?"; stop_vd
  done
  for v in "W1|freeform windows, system decorations on|" \
           "W2|freeform windows, --no-vd-system-decorations|--no-vd-system-decorations"; do
    IFS='|' read -r id note flags <<EOF
$v
EOF
    p4run "$id" "$note" $flags || continue
    launch "$(comp "$A")" "$VD"; launch "$(comp "$B")" "$VD"
    ask "$id" "Windows have a caption bar with close/maximize (y/n)?"
    ask "$id" "OriginOS bars on the virtual display (none / status / nav / taskbar)?"
    ask "$id" "Home behind the windows (vivo desktop / Conduit grid / blank)?"
    ask "$id" "Dragging a caption moves the window, dragging an edge resizes it (y/n, y/n)?"; stop_vd
  done
  if p4run S1 "Keep Phone Screen Off with cmd display power-off 0: watch the phone" --start-app="$A"; then
    PWR_OFF=1; sh1 cmd display power-off 0
    ask S1 "Phone screen fully black (y/n)?"; ask S1 "PC Mode window still responds while it is off (y/n)?"
    power_on0; PWR_OFF=0; sleep 1
    ask S1 "After power-on, lock screen showing (y/n)?"; stop_vd
  fi
  PWR_OFF=1
  if p4run S2 "Fallback scrcpy --turn-screen-off: watch the phone" --turn-screen-off --start-app="$A"; then
    ask S2 "Phone screen fully black (y/n)?"; ask S2 "PC Mode window still responds (y/n)?"; stop_vd; sleep 1.5
    ask S2 "After the window closed, phone screen back on without the lock screen (y/n)?"
  fi
  case "$(pstate)" in *powerMode=Off*) power_on0;; esac; PWR_OFF=0
  PM=1
  if p4run K5 "App Window config (display set to fullscreen): click the search field and type" \
       --keyboard=uhid --display-ime-policy=local --start-app="$A"; then
    ask K5 "Soft keyboard shown where (none / virtual display / phone)?"; ask K5 "Typed text arrived (y/n)?"; stop_vd
  fi; }

hdr "device"
for p in ro.product.model ro.build.version.release ro.build.version.sdk ro.build.display.id ro.vivo.os.name ro.vivo.os.version; do
  echo "$p=$(sh1 getprop $p)"; done
echo "wm: $(sh1 wm size | tr '\n' ' ') $(sh1 wm density | tr '\n' ' ')"
echo "usb: $(sh1 getprop sys.usb.state)"
echo "scrcpy: $SCRCPY ($("$SCRCPY" --version 2>/dev/null | head -1))"
echo "apps: A=$A B=$B  fixtures: $OUT"
ensure_unlocked
case "$MODE" in
  p4) p4_checks; exit 0;;
  latency) timing_baseline; scenario L "latency, current flags"; exit 0;;
  cp4) cp4_checks; exit 0;;
  toggle) p1_toggle_test; exit 0;;
  launcher) launcher_check; exit 0;;
  desktop) SF0=$(sfids | tr '\n' ' '); desktop_test; exit 0;;
  ime) ime_checks; exit 0;;
  extra) SF0=$(sfids | tr '\n' ' '); extra_checks; hdr "P8a media volume over adb"; vol_test; exit 0;;
  full) ;;
  *) echo "MODE must be full, extra, toggle, desktop, ime, launcher, p4, latency or cp4"; exit 2;;
esac

SF0=$(sfids | tr '\n' ' ')
hdr "P1 features, flags and shell surface"
sh1 pm list features | grep -iE 'freeform|picture_in_picture|\.pc$|desktop'
for k in $KEYS desktop_mode override_desktop_mode_features; do echo "global $k=$(get "$k")"; done
echo "secure show_ime_with_hard_keyboard=$(sh1 settings get secure show_ime_with_hard_keyboard)"
echo "supports-multiwindow: $(sh1 am supports-multiwindow)"
for ns in global secure system; do
  sh1 settings list "$ns" | grep -iE 'freeform|desktop|multi_?window|resiz|small_?window|float(ing)?_?win' | sed "s/^/$ns: /" | head -12
done
sh1 getprop | grep -iE 'desktop_mode|freeform|multiwindow' | head -10
sh1 cmd window help 2>/dev/null | grep -iE 'windowing|freeform|desktop' | head -10
sh1 am help 2>/dev/null | grep -E 'stack|task|resize|move-task|remove' | head -20
echo "SurfaceFlinger display ids: $SF0"
p1_toggle_test
hdr "timing baseline"; timing_baseline

scenario 1 "current flags"
put enable_freeform_support 1; put force_desktop_mode_on_external_displays 1; sleep 1
hdr "P1 phone screen with freeform flags on (should stay fullscreen)"; modeon 0
scenario 2 "freeform + force desktop mode on external displays"
hdr "P1b phone screen after scenario 2"; modeon 0
hdr "P2c App Window display with flags on: --start-app"
start_vd2 --start-app="$B"; sleep 2.5; if isnum "$VD2"; then modeon "$VD2"; fi; stop_vd2
hdr "P2c App Window display with flags on: am start --windowingMode 1"
start_vd2; if isnum "$VD2"; then launch "$(comp "$B")" "$VD2" 1; sleep 1.5; modeon "$VD2"; fi; stop_vd2
put force_resizable_activities 1; sleep 1
scenario 3 "+ force_resizable_activities"
restore1 force_resizable_activities "$O3"; sleep 1
hdr "P2b reuse: B open on the phone, then launched on the virtual display"
sh1 am start -W --display 0 -n "$(comp "$B")" | grep Status
start_vd; if isnum "$VD"; then launch "$(comp "$B")" "$VD"; sleep 1.5; echo "  B: $(where "$B" | tr '\n' ';')"; fi; stop_vd
hdr "P5 teardown with --no-vd-destroy-content (A may now show on the phone)"
start_vd --no-vd-destroy-content; if isnum "$VD"; then launch "$(comp "$A")" "$VD"; sleep 1.5; fi; stop_vd
echo "  A after exit: $(where "$A" | tr '\n' ';')"
hdr "P5 teardown default (destroy content)"
start_vd; if isnum "$VD"; then launch "$(comp "$A")" "$VD"; sleep 1.5; echo "  A before exit: $(where "$A" | tr '\n' ';')"; fi; stop_vd
echo "  A after exit: $(where "$A" | tr '\n' ';')"
hdr "P5 encoder ceiling"; enc 2940x1912/320 h265; enc 2560x1600/280 h264; enc 3456x2234/320 h265
extra_checks
hdr "P8a media volume over adb"; vol_test
hdr "P8b keep phone screen off"
start_vd --start-app="$A"; if isnum "$VD"; then sleep 1.5; power_test; fi; stop_vd
screen_off_fallback_test
