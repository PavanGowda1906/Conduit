#!/usr/bin/env bash
# Puts scrcpy itself into DIR/scrcpy, for App windows and recordings: Fedora has no scrcpy, Ubuntu 24.04 one that is
# too old. It is scrcpy's own release for Linux (Apache-2.0; its libraries are inside), only kept when its SHA-256
# is the pinned one, and there is one for x86-64 only. adb and the phone-side file come from elsewhere
# (fetch-scrcpy-server.sh).
#
#   bash linux/scripts/fetch-scrcpy-client.sh DIR
set -euo pipefail

version=5.0.1
sha256=9f969d30cc574816077edecda65719c1c70b0aee1df1ba5fa00779ac07b8fd6e
name="scrcpy-linux-x86_64-v$version"
url="https://github.com/Genymobile/scrcpy/releases/download/v$version/$name.tar.gz"

dir="${1:?usage: fetch-scrcpy-client.sh DIR}"
install -d "$dir"
tmp="$(mktemp -d "$dir/.scrcpy-client.XXXXXX")"
trap 'rm -rf -- "$tmp"' EXIT
curl -fsSL --proto '=https' --max-time 300 -o "$tmp/client.tar.gz" "$url"
echo "$sha256  $tmp/client.tar.gz" | sha256sum --check --status ||
  { echo "scrcpy $version does not match its pinned SHA-256; not using it" >&2; exit 1; }
tar -xzf "$tmp/client.tar.gz" -C "$tmp" "$name/scrcpy" "$name/scrcpy.png" "$name/disconnected.png" "$name/LICENSE"
rm -rf -- "$dir/scrcpy"
install -d "$dir/scrcpy"
install -m755 "$tmp/$name/scrcpy" "$dir/scrcpy/scrcpy"
install -m644 "$tmp/$name/scrcpy.png" "$tmp/$name/disconnected.png" "$tmp/$name/LICENSE" "$dir/scrcpy/"
