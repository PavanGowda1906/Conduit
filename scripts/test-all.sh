#!/usr/bin/env bash
# Runs every test suite. Set SKIP_ANDROID=1 / SKIP_MACOS=1 to skip a platform.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
cd "$ROOT"

echo "== cargo test --workspace"
cargo test --workspace

echo "== script tests (scripts/tests)"
python3 -m unittest discover -s scripts/tests

if [ -z "${SKIP_ANDROID:-}" ]; then
  echo "== android unit tests + assembleDebug"
  # shellcheck source=scripts/android-env.sh
  . "$ROOT/scripts/android-env.sh"
  (cd android && ./gradlew --no-daemon :app:testDebugUnitTest :app:assembleDebug)
fi

if [ -z "${SKIP_MACOS:-}" ]; then
  echo "== macOS build"
  bash scripts/build-rust-ffi.sh
  (cd macos && xcodegen generate --quiet)
  xcodebuild -project macos/Conduit.xcodeproj -scheme Conduit -configuration Debug \
    build CODE_SIGNING_ALLOWED=NO | tail -5
fi
