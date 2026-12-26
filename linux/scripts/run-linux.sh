#!/usr/bin/env bash
# Builds the Linux workspace (linux/Cargo.toml) and runs the `conduit` GTK app from the build tree.
#
# Usage: bash linux/scripts/run-linux.sh [--release] [--] [app arguments...]
#   --release   optimized build (use it for any performance measurement)
#   --          everything after it is passed to the app, e.g. `-- --hidden`
#
# Nothing here talks to a phone or installs anything. The app itself selects the phone safely
# (CONDUIT_PHONE_SERIAL / ANDROID_SERIAL, or exactly one USB phone with the companion installed).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
MANIFEST="$ROOT/linux/Cargo.toml"
profile=debug
app_args=()

while (($#)); do
    case "$1" in
        --release) profile=release ;;
        --) shift; app_args+=("$@"); break ;;
        -h|--help) sed -n '2,9p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) app_args+=("$1") ;;
    esac
    shift
done

if ! command -v cargo >/dev/null 2>&1; then
    echo "cargo not found. Install Rust (Arch: pacman -S rustup && rustup default stable)." >&2
    exit 1
fi
if command -v pkg-config >/dev/null 2>&1; then
    for lib in gtk4 libadwaita-1; do
        if ! pkg-config --exists "$lib"; then
            echo "pkg-config cannot find $lib. Install the GTK4 and libadwaita development files" >&2
            echo "(Arch: gtk4 libadwaita; Fedora: gtk4-devel libadwaita-devel; Ubuntu: libgtk-4-dev libadwaita-1-dev)." >&2
            exit 1
        fi
    done
fi

cargo_args=(build --manifest-path "$MANIFEST" -p conduit-gtk --bin conduit)
[[ "$profile" == release ]] && cargo_args+=(--release)
cargo "${cargo_args[@]}"

# Honour a custom target dir (CARGO_TARGET_DIR or build.target-dir) by asking cargo where it builds.
target_dir="${CARGO_TARGET_DIR:-}"
if [[ -z "$target_dir" ]]; then
    target_dir="$(cargo metadata --manifest-path "$MANIFEST" --format-version 1 --no-deps 2>/dev/null \
        | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')"
fi
target_dir="${target_dir:-$ROOT/linux/target}"
binary="$target_dir/$profile/conduit"
if [[ ! -x "$binary" ]]; then
    echo "build finished but $binary is missing" >&2
    exit 1
fi

for tool in adb scrcpy; do
    command -v "$tool" >/dev/null 2>&1 || echo "note: $tool not found in PATH; the app will report it as missing" >&2
done

exec "$binary" "${app_args[@]}"
