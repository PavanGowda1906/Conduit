#!/usr/bin/env bash
# Development only: build the macOS desktop build, sign it with the stable "Conduit Local Dev"
# identity (so Keychain access survives rebuilds without prompting), and launch it.
# Quit Conduit.app (the Mac app) first when testing against a phone: the phone keeps one session.
set -euo pipefail
cd "$(dirname "$0")/.."
APP=build/macos/Build/Products/Debug/conduit_windows.app
pkill -f "$APP/Contents/MacOS" 2>/dev/null || true
flutter build macos --debug
if security find-identity -v -p codesigning | grep -q "Conduit Local Dev"; then
  codesign --force --deep --sign "Conduit Local Dev" "$APP"
else
  echo "warning: no 'Conduit Local Dev' identity; Keychain will prompt after each rebuild" >&2
fi
open "$APP"
