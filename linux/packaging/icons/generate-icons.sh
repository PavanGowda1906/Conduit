#!/usr/bin/env bash
# Renders the Linux hicolor icon theme files for Conduit from the master icon.
#
#   source : branding/icon/conduit-icon-square.svg (1024x1024, the master icon for Windows, Linux, README)
#   output : linux/packaging/icons/hicolor/<N>x<N>/apps/io.conduit.Conduit.png  (16 .. 512)
#            linux/packaging/icons/hicolor/scalable/apps/io.conduit.Conduit.svg
#            linux/packaging/icons/hicolor/symbolic/apps/io.conduit.Conduit-symbolic.svg (from the monochrome mark)
#
# The icon name matches the application id (io.conduit.Conduit) so GNOME Shell, KDE and the desktop file all
# resolve it without a lookup table. Rasterizer: rsvg-convert, else ImageMagick (magick), else Inkscape.
# Run after changing the master SVG; the generated files are committed so packaging needs no SVG tooling.
#
# Usage: bash linux/packaging/icons/generate-icons.sh [--check]
#   --check  only verify every expected file exists and has the right pixel size (no rendering).
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
SRC="$ROOT/branding/icon/conduit-icon-square.svg"
SYMBOLIC_SRC="$ROOT/branding/icon/menubar-template-connected.svg"
OUT="$HERE/hicolor"
APP_ID="io.conduit.Conduit"
SIZES=(16 24 32 48 64 128 256 512)

png_size() {
    # Prints "WxH" from the PNG IHDR chunk (bytes 16..23, big endian) without extra tools.
    local hex
    hex="$(od -An -tx1 -j16 -N8 "$1" | tr -d ' \n')"
    printf '%dx%d\n' "$((16#${hex:0:8}))" "$((16#${hex:8:8}))"
}

check() {
    local failed=0 size file
    for size in "${SIZES[@]}"; do
        file="$OUT/${size}x${size}/apps/$APP_ID.png"
        if [[ ! -f "$file" ]]; then
            echo "missing: ${file#"$ROOT"/}" >&2; failed=1; continue
        fi
        if [[ "$(png_size "$file")" != "${size}x${size}" ]]; then
            echo "wrong size: ${file#"$ROOT"/} is $(png_size "$file")" >&2; failed=1
        fi
    done
    [[ -f "$OUT/scalable/apps/$APP_ID.svg" ]] || { echo "missing: scalable SVG" >&2; failed=1; }
    return "$failed"
}

render() {
    local size="$1" dest="$2"
    if command -v rsvg-convert >/dev/null 2>&1; then
        rsvg-convert --width "$size" --height "$size" --keep-aspect-ratio --format png --output "$dest" "$SRC"
    elif command -v magick >/dev/null 2>&1; then
        magick -background none -density 384 "$SRC" -resize "${size}x${size}" "PNG32:$dest"
    elif command -v inkscape >/dev/null 2>&1; then
        inkscape --export-type=png --export-width="$size" --export-height="$size" \
            --export-filename="$dest" "$SRC" >/dev/null 2>&1
    else
        echo "No SVG rasterizer found. Install librsvg (rsvg-convert), imagemagick or inkscape." >&2
        return 1
    fi
}

if [[ "${1:-}" == "--check" ]]; then
    check && echo "icons OK"
    exit
fi
[[ -f "$SRC" ]] || { echo "master icon not found: $SRC" >&2; exit 1; }

for size in "${SIZES[@]}"; do
    dir="$OUT/${size}x${size}/apps"
    mkdir -p "$dir"
    render "$size" "$dir/$APP_ID.png"
done
mkdir -p "$OUT/scalable/apps"
cp "$SRC" "$OUT/scalable/apps/$APP_ID.svg"
if [[ -f "$SYMBOLIC_SRC" ]]; then
    mkdir -p "$OUT/symbolic/apps"
    cp "$SYMBOLIC_SRC" "$OUT/symbolic/apps/$APP_ID-symbolic.svg"
fi
check
echo "icons written to ${OUT#"$ROOT"/}"
