#!/usr/bin/env bash
# Puts scrcpy's phone-side file into DIR as scrcpy-server-<version>, for the mirror inside Conduit
# (conduit-mirror/src/install.rs, OWN). It is scrcpy's own release file (Apache-2.0), the same one the Mac app
# carries (scripts/build-scrcpy.sh), and is only kept when its SHA-256 is the pinned one.
#
#   bash linux/scripts/fetch-scrcpy-server.sh DIR
set -euo pipefail

version=5.0.1
sha256=764eb6f79811d5211fe9df341120882ba9994c7a61b897d7bf3fb662e53bc536
url="https://github.com/Genymobile/scrcpy/releases/download/v$version/scrcpy-server-v$version"

dir="${1:?usage: fetch-scrcpy-server.sh DIR}"
file="$dir/scrcpy-server-$version"
good() { [[ -f "$1" ]] && echo "$sha256  $1" | sha256sum --check --status; }

good "$file" && exit 0
install -d "$dir"
tmp="$(mktemp "$dir/.scrcpy-server.XXXXXX")"
trap 'rm -f "$tmp"' EXIT
curl -fsSL --proto '=https' --max-time 120 -o "$tmp" "$url"
good "$tmp" || { echo "scrcpy-server $version does not match its pinned SHA-256; not using it" >&2; exit 1; }
chmod 644 "$tmp"
mv -f "$tmp" "$file"
