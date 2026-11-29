#!/usr/bin/env bash
# Mounts the in-memory mock phone through NetFS + Basic auth and checks df, auth, argv and the
# volume name, using the same nil-mountpath NetFS call as MountManager.
# Usage: scripts/webdav-mount-check.sh [127.0.0.1|localhost] [volume name]
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
cd "$ROOT"
cargo build -q -p conduit-webdav --example mock_server
BIN="$(mktemp -d)/webdav-mount-check"
trap 'rm -rf "$(dirname "$BIN")"' EXIT
swiftc -O -framework NetFS scripts/webdav-mount-check.swift -o "$BIN"
"$BIN" "$ROOT/target/debug/examples/mock_server" "${1:-127.0.0.1}" "${2:-Pixel 8 Pro}"
