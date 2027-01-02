#!/usr/bin/env bash
# Rebuilds the Rust FFI and the macOS app, signs the bundle, then relaunches the menu-bar app.
# Use after any Rust or Swift change; `open` alone keeps running the old binary.
#   scripts/run-macos.sh            debug FFI + Debug app (fast iteration)
#   scripts/run-macos.sh --release  universal release FFI + Release app
# Regenerates macos/Conduit.xcodeproj when xcodegen is installed, so new Swift
# files are picked up automatically.
#
# Signing: xcodebuild runs with CODE_SIGNING_ALLOWED=NO, which leaves only the linker's ad-hoc
# signature on the executable: Identifier=Conduit and "Info.plist=not bound". macOS Local
# Network privacy then silently refuses every LAN connection when the app is opened through
# LaunchServices (no prompt, no entry in System Settings). So the finished bundle is always
# signed here, with Info.plist bound and the bundle identifier as the signing identifier:
#   1. "Conduit Local Dev" (a local self-signed code-signing certificate), else
#   2. the first "Apple Development" identity, else
#   3. ad-hoc ("-"), still bundle-level so Info.plist is bound.
# A stable certificate (1 or 2) keeps the Local Network and Keychain grants across rebuilds;
# ad-hoc changes identity on every build, so macOS may ask again.
#
# Every config is staged to one fixed path, macos/.build/Conduit.app, and only that copy is
# opened, so macOS always sees the same app.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

CONFIG=Debug
FFI_ARGS=(--dev)
if [ "${1:-}" = "--release" ]; then
  CONFIG=Release
  FFI_ARGS=()
elif [ -n "${1:-}" ]; then
  echo "usage: $0 [--release]" >&2
  exit 2
fi

fail() { echo "error: $*" >&2; exit 1; }

if command -v xcodegen >/dev/null 2>&1; then
  echo "== xcodegen"
  (cd macos && xcodegen generate --quiet)
fi

echo "== Rust FFI"
bash scripts/build-rust-ffi.sh "${FFI_ARGS[@]}"

echo "== scrcpy runtime rotation"
bash scripts/build-scrcpy.sh

echo "== macOS app ($CONFIG)"
LOG="$(mktemp -t conduit-xcodebuild)"
trap 'rm -f "$LOG"' EXIT
if ! xcodebuild -project macos/Conduit.xcodeproj -scheme Conduit -configuration "$CONFIG" \
  -derivedDataPath macos/.build build CODE_SIGNING_ALLOWED=NO >"$LOG" 2>&1; then
  tail -40 "$LOG" >&2
  exit 1
fi

BUILT="$ROOT/macos/.build/Build/Products/$CONFIG/Conduit.app"
[ -d "$BUILT" ] || fail "build did not produce $BUILT"

# One fixed path for every config.
APP="$ROOT/macos/.build/Conduit.app"
rm -rf "$APP"
ditto "$BUILT" "$APP"

# The runtime-rotation client is staged outside the app so a missing build falls
# back to Homebrew scrcpy (which relaunches on rotation) instead of shipping a
# half-configured bundle. Copied before signing: changing the bundle afterwards breaks the seal.
HELPER="$APP/Contents/Resources/scrcpy-conduit"
if [ -x "$ROOT/macos/.build/scrcpy/scrcpy-conduit" ] \
   && [ -f "$ROOT/macos/.build/scrcpy/scrcpy-server" ]; then
  mkdir -p "$APP/Contents/Resources"
  cp "$ROOT/macos/.build/scrcpy/scrcpy-conduit" "$HELPER"
  cp "$ROOT/macos/.build/scrcpy/scrcpy-server" "$APP/Contents/Resources/scrcpy-server"
  if [ -d "$ROOT/macos/.build/scrcpy/scrcpy-icons" ]; then
    cp -R "$ROOT/macos/.build/scrcpy/scrcpy-icons" "$APP/Contents/Resources/scrcpy-icons"
  fi
  echo "== bundled scrcpy-conduit (runtime camera rotation)"
else
  rm -rf "$HELPER" "$APP/Contents/Resources/scrcpy-server" "$APP/Contents/Resources/scrcpy-icons"
  echo "warning: no patched scrcpy; the camera falls back to Homebrew scrcpy (relaunch on rotation)" >&2
fi

# adb (scripts/build-adb.sh) and the phone app, when they have been built here. Without them Conduit uses the
# adb of this Mac, and its guide shows where to download the phone app.
if [ -x "$ROOT/macos/.build/adb/adb" ]; then
  cp "$ROOT/macos/.build/adb/adb" "$APP/Contents/Resources/adb"
  cp -R "$ROOT/macos/.build/adb/adb-licenses" "$APP/Contents/Resources/adb-licenses"
  echo "== bundled adb"
fi
PHONE_APP="$ROOT/android/app/build/outputs/apk/optimized/app-optimized.apk"
if [ -f "$PHONE_APP" ]; then
  cp "$PHONE_APP" "$APP/Contents/Resources/Conduit-Companion.apk"
  echo "== bundled the phone app"
fi

echo "== code signing"
BUNDLE_ID="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$APP/Contents/Info.plist")"

# Sign by certificate hash, so two certificates with the same name can never be ambiguous.
IDENTITIES="$(security find-identity -v -p codesigning 2>/dev/null || true)"
IDENTITY="$(awk -F'"' '/"Conduit Local Dev"/ { split($1, a, " "); print a[2]; exit }' <<<"$IDENTITIES")"
IDENTITY_NAME="Conduit Local Dev"
if [ -z "$IDENTITY" ]; then
  IDENTITY="$(awk -F'"' '/"Apple Development: / { split($1, a, " "); print a[2]; exit }' <<<"$IDENTITIES")"
  IDENTITY_NAME="$(awk -F'"' '/"Apple Development: / { print $2; exit }' <<<"$IDENTITIES")"
fi
if [ -z "$IDENTITY" ]; then
  IDENTITY="-"
  IDENTITY_NAME="ad-hoc"
  echo "warning: no code-signing certificate; signing ad-hoc (macOS may ask for Local Network access again after each rebuild)" >&2
fi
echo "identity: $IDENTITY_NAME"

# --timestamp=none: never contact a timestamp server (local build, zero network).
if [ -f "$HELPER" ]; then
  codesign --force --timestamp=none --sign "$IDENTITY" --identifier "$BUNDLE_ID.scrcpy" "$HELPER" \
    || fail "could not sign $HELPER"
fi
if [ -f "$APP/Contents/Resources/adb" ]; then
  codesign --force --timestamp=none --sign "$IDENTITY" --identifier "$BUNDLE_ID.adb" "$APP/Contents/Resources/adb" \
    || fail "could not sign adb"
fi
codesign --force --deep --timestamp=none --sign "$IDENTITY" --identifier "$BUNDLE_ID" "$APP" \
  || fail "could not sign $APP"

# Fail loudly unless Info.plist is bound and the identifier is the bundle id.
SIG="$(codesign -dvvv "$APP" 2>&1)"
if grep -q "Info.plist=not bound" <<<"$SIG"; then
  fail "Info.plist is not bound to the signature; macOS Local Network privacy would block Conduit"
fi
grep -q "^Info.plist entries=" <<<"$SIG" || fail "signature has no bound Info.plist"
grep -qx "Identifier=$BUNDLE_ID" <<<"$SIG" \
  || fail "signing identifier is not $BUNDLE_ID: $(grep '^Identifier=' <<<"$SIG")"
codesign --verify --strict --deep "$APP" || fail "codesign --verify failed for $APP"
grep -E "^(Identifier|Authority|Signature|Info.plist entries|TeamIdentifier)=" <<<"$SIG" | sed 's/^/  /'

# A running LSUIElement app keeps its old binary; quit it before opening the new one.
osascript -e "if application id \"$BUNDLE_ID\" is running then tell application id \"$BUNDLE_ID\" to quit" \
  >/dev/null 2>&1 || true
# Only this checkout's staged app, matched on the exact executable path: `pkill -f` on a
# substring also killed Conduit builds running from other checkouts.
staged_pids() {
  ps -axo pid=,comm= 2>/dev/null | awk -v exe="$APP/Contents/MacOS/Conduit" '
    { pid = $1; sub(/^ *[0-9]+ +/, ""); if ($0 == exe) print pid }' || true
}
for _ in $(seq 1 30); do
  [ -n "$(staged_pids)" ] || break
  sleep 0.1
done
for pid in $(staged_pids); do kill "$pid" 2>/dev/null || true; done

# Forget stale build products with this bundle id (old DerivedData and /tmp build folders,
# and the unstaged copy above) so LaunchServices only knows the staged app. Removes index
# entries only, never files; /Applications and other installs are left alone.
LSREG=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
if [ -x "$LSREG" ]; then
  while IFS= read -r stale; do
    [ "$stale" = "$APP" ] && continue
    case "$stale" in
      */Build/Products/*/Conduit.app) ;;
      *) continue ;;
    esac
    if [ -f "$stale/Contents/Info.plist" ]; then
      id="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$stale/Contents/Info.plist" 2>/dev/null || true)"
      [ "$id" = "$BUNDLE_ID" ] || continue
    fi
    "$LSREG" -u "$stale" >/dev/null 2>&1 || true
  done < <("$LSREG" -dump 2>/dev/null | sed -n 's/^path:[[:space:]]*\(.*Conduit\.app\) (0x[0-9a-f]*)$/\1/p' | sort -u)
  "$LSREG" -f "$APP" >/dev/null 2>&1 || true
fi

# A copy from another folder that is still open would make this one hand over and quit (SecondCopy.swift).
OTHER="$(ps -axo comm= | grep '/Conduit\.app/Contents/MacOS/Conduit$' | grep -vxF "$APP/Contents/MacOS/Conduit" | head -1 || true)"
[ -z "$OTHER" ] || fail "another copy of Conduit is open, quit it first: ${OTHER%/Contents/*}"

open "$APP"
echo "Launched $APP"
echo "Conduit is a menu-bar app: use its icon in the macOS menu bar."
