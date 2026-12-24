#!/usr/bin/env bash
# Resolves the one phone Conduit's Linux probes and live checks may address (CLAUDE.md rules 2 and 3).
#
# Usage:
#   linux/scripts/probes/phone-serial.sh              # prints the serial on stdout, or fails
#   linux/scripts/probes/phone-serial.sh --self-test  # canned `adb devices -l` lists, no device, no adb
#   source linux/scripts/probes/phone-serial.sh && s="$(conduit_phone_serial)"
#
# A serial is eligible only when its `adb devices -l` line
#   - is in state `device`,
#   - has both `usb:` and `model:` fields (ADB gadgets such as an Arduino have no `model:`),
#   - is not a TCP `host:port` serial (so never `:5555`, the Shizuku port), not a `127.0.0.1:` bridge serial,
#     not an mDNS `._adb-tls-connect._tcp` serial, and contains only [A-Za-z0-9._-],
# and `adb -s <serial> shell pm path com.conduit.companion` prints a `package:` line.
# CONDUIT_PHONE_SERIAL (then ANDROID_SERIAL) pins the choice; the pinned serial must still pass every check
# above. Exactly one match is a phone; zero or several mean "no phone". There is never a fallback to plain
# `adb` or to the first listed device.
#
# Exit codes: 0 one phone (serial on stdout), 1 no phone, 2 several phones, 3 adb missing or bad usage.
# Only `adb devices -l` (a host query) and `adb -s <serial> shell pm path ...` are ever run.

CONDUIT_PKG="com.conduit.companion"

# Prints the eligible USB serials from `adb devices -l` text on stdin, one per line.
conduit_usb_serials() {
  awk '
    $2 != "device" { next }
    {
      usb = 0; model = 0
      for (i = 3; i <= NF; i++) {
        if ($i ~ /^usb:./) usb = 1
        if ($i ~ /^model:./) model = 1
      }
      s = $1
      if (!usb || !model) next
      if (s ~ /:/) next                      # host:port, :5555, 127.0.0.1: bridge serials
      if (s ~ /\._adb-tls-connect\._tcp/) next # mDNS serials
      if (s ~ /^127\.0\.0\.1/) next
      if (s !~ /^[A-Za-z0-9._-]+$/) next
      print s
    }'
}

# Default backends; --self-test replaces them with canned data.
_conduit_adb_bin() {
  if [ -n "${CONDUIT_ADB:-}" ]; then printf '%s\n' "$CONDUIT_ADB"; return 0; fi
  command -v adb 2>/dev/null
}
_conduit_list_devices() {
  local adb; adb="$(_conduit_adb_bin)" || return 3
  "$adb" devices -l 2>/dev/null
}
_conduit_has_companion() {
  local adb; adb="$(_conduit_adb_bin)" || return 1
  local -a cmd=("$adb" -s "$1" shell pm path "$CONDUIT_PKG")
  if command -v timeout >/dev/null 2>&1; then cmd=(timeout 10 "${cmd[@]}"); fi
  "${cmd[@]}" 2>/dev/null | grep -q '^package:'
}

# Prints the phone serial; returns 0, 1 (none), 2 (several) or 3 (adb missing).
conduit_phone_serial() {
  local listed pinned="${CONDUIT_PHONE_SERIAL:-${ANDROID_SERIAL:-}}" s
  local -a found=()
  if ! _conduit_adb_bin >/dev/null && [ "${_CONDUIT_FAKE:-0}" != 1 ]; then
    echo "error: adb not found (Arch: android-tools; Fedora: android-tools; Ubuntu: adb)" >&2
    return 3
  fi
  listed="$(_conduit_list_devices | conduit_usb_serials)"
  if [ -n "$pinned" ]; then
    if ! grep -qxF -- "$pinned" <<<"$listed"; then
      echo "error: pinned serial is not an attached USB Android device in state 'device'" >&2
      return 1
    fi
    listed="$pinned"
  fi
  while IFS= read -r s; do
    [ -n "$s" ] || continue
    if _conduit_has_companion "$s"; then found+=("$s"); fi
  done <<<"$listed"
  case "${#found[@]}" in
    1) printf '%s\n' "${found[0]}"; return 0 ;;
    0) echo "error: no USB Android device has $CONDUIT_PKG installed (set CONDUIT_PHONE_SERIAL)" >&2; return 1 ;;
    *) echo "error: ${#found[@]} USB phones have $CONDUIT_PKG installed; set CONDUIT_PHONE_SERIAL" >&2; return 2 ;;
  esac
}

# ------------------------------------------------------------------ self-test

_conduit_self_test() {
  _CONDUIT_FAKE=1
  local fake_list="" fake_installed=""
  _conduit_list_devices() { printf '%s' "$fake_list"; }
  _conduit_has_companion() { grep -qxF -- "$1" <<<"$fake_installed"; }

  local pass=0 fail=0
  # check <name> <expected exit> <expected stdout> <pinned> <installed serials> <device list>
  check() {
    local name="$1" want_rc="$2" want_out="$3" out rc
    fake_installed="$5"
    fake_list="$6"
    out="$(CONDUIT_PHONE_SERIAL="$4" ANDROID_SERIAL="" conduit_phone_serial 2>/dev/null)"
    rc=$?
    if [ "$rc" = "$want_rc" ] && [ "$out" = "$want_out" ]; then
      pass=$((pass + 1)); printf 'ok    %s\n' "$name"
    else
      fail=$((fail + 1)); printf 'FAIL  %s (rc=%s want %s, out=%q want %q)\n' "$name" "$rc" "$want_rc" "$out" "$want_out"
    fi
  }

  local hdr=$'List of devices attached\n'
  local phone=$'PHONE01            device usb:1-2 product:PD2437 model:V2437 device:PD2437 transport_id:3\n'
  local phone2=$'PHONE02            device usb:1-3 product:x model:Pixel_9 device:y transport_id:4\n'
  local arduino=$'ARDUINO1           device usb:1-4 transport_id:5\n'
  local tcp5555=$'192.168.1.20:5555  device product:PD2437 model:V2437 device:PD2437 transport_id:6\n'
  local tcpusb=$'192.168.1.20:41234 device usb:1-2 product:PD2437 model:V2437 transport_id:7\n'
  local bridge=$'127.0.0.1:50123    device usb:0 product:PD2437 model:V2437 device:PD2437 transport_id:8\n'
  local mdns=$'adb-PHONE01-AbCdEf._adb-tls-connect._tcp device usb:1-2 product:PD2437 model:V2437 transport_id:9\n'
  local unauth=$'PHONE03            unauthorized usb:1-5 transport_id:10\n'
  local offline=$'PHONE04            offline usb:1-6 model:V2437 transport_id:11\n'
  local weird=$'PHO$NE5            device usb:1-7 model:V2437 transport_id:12\n'

  check "empty list"                        1 ""        ""        ""                    "$hdr"
  check "one phone"                         0 PHONE01   ""        "PHONE01"             "$hdr$phone"
  check "phone without companion"           1 ""        ""        ""                    "$hdr$phone"
  check "arduino has no model:"             1 ""        ""        "ARDUINO1"            "$hdr$arduino"
  check "phone plus arduino"                0 PHONE01   ""        $'PHONE01\nARDUINO1' "$hdr$phone$arduino"
  check "tcp :5555 excluded"                1 ""        ""        "192.168.1.20:5555"   "$hdr$tcp5555"
  check "host:port with usb: excluded"      1 ""        ""        "192.168.1.20:41234"  "$hdr$tcpusb"
  check "127.0.0.1 bridge excluded"         1 ""        ""        "127.0.0.1:50123"     "$hdr$bridge"
  check "mDNS serial excluded"              1 ""        ""        "adb-PHONE01-AbCdEf._adb-tls-connect._tcp" "$hdr$mdns"
  check "unauthorized and offline excluded" 1 ""        ""        $'PHONE03\nPHONE04'  "$hdr$unauth$offline"
  check "bad characters excluded"           1 ""        ""        'PHO$NE5'             "$hdr$weird"
  check "phone among network serials"       0 PHONE01   ""        $'PHONE01\n192.168.1.20:5555\n127.0.0.1:50123' "$hdr$tcp5555$phone$bridge$mdns"
  check "two phones means no phone"         2 ""        ""        $'PHONE01\nPHONE02'  "$hdr$phone$phone2"
  check "one of two has the companion"      0 PHONE02   ""        "PHONE02"             "$hdr$phone$phone2"
  check "pinned picks among two"            0 PHONE02   PHONE02   $'PHONE01\nPHONE02'  "$hdr$phone$phone2"
  check "pinned but not attached"           1 ""        PHONE09   "PHONE09"             "$hdr$phone"
  check "pinned bridge serial refused"      1 ""        "127.0.0.1:50123" "127.0.0.1:50123" "$hdr$bridge"
  check "pinned :5555 serial refused"       1 ""        "192.168.1.20:5555" "192.168.1.20:5555" "$hdr$tcp5555"
  check "pinned arduino refused"            1 ""        ARDUINO1  "ARDUINO1"            "$hdr$arduino"
  check "pinned without companion"          1 ""        PHONE01   ""                    "$hdr$phone"

  # ANDROID_SERIAL is honoured when CONDUIT_PHONE_SERIAL is unset.
  fake_installed=$'PHONE01\nPHONE02'; fake_list="$hdr$phone$phone2"
  local out rc
  out="$(CONDUIT_PHONE_SERIAL="" ANDROID_SERIAL=PHONE01 conduit_phone_serial 2>/dev/null)"; rc=$?
  if [ "$rc" = 0 ] && [ "$out" = PHONE01 ]; then pass=$((pass + 1)); echo "ok    ANDROID_SERIAL override"
  else fail=$((fail + 1)); echo "FAIL  ANDROID_SERIAL override (rc=$rc)"; fi

  printf '%d passed, %d failed\n' "$pass" "$fail"
  [ "$fail" = 0 ]
}

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  set -uo pipefail
  case "${1:-}" in
    --self-test) _conduit_self_test; exit $? ;;
    "") conduit_phone_serial; exit $? ;;
    -h|--help) sed -n '2,21p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "usage: $0 [--self-test]" >&2; exit 3 ;;
  esac
fi
