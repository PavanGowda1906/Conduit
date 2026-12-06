#!/usr/bin/env bash
# Installs Conduit for the current user (no root): the app folder under
# ${XDG_DATA_HOME:-~/.local/share}/conduit-app, a `conduit` launcher in ~/.local/bin, the menu entry
# and the icon. `./install.sh --uninstall` removes them again (pairing and settings stay in
# ~/.config/conduit and your keyring).
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
app="$data/conduit-app"
bin="$HOME/.local/bin"
desktop="$data/applications/com.conduit.linux.desktop"
icon="$data/icons/hicolor/512x512/apps/com.conduit.linux.png"

if [[ "${1:-}" == "--uninstall" ]]; then
  rm -rf -- "$app"
  rm -f -- "$bin/conduit" "$desktop" "$icon"
  command -v update-desktop-database >/dev/null && update-desktop-database "$data/applications" || true
  echo "Conduit removed. Settings remain in ${XDG_CONFIG_HOME:-$HOME/.config}/conduit."
  exit 0
fi

[[ -x "$here/conduit" ]] || { echo "Run install.sh from the unpacked Conduit folder." >&2; exit 1; }
[[ "$(realpath "$here")" != "$(realpath -m "$app")" ]] || { echo "Conduit is already installed here." >&2; exit 1; }

mkdir -p "$app" "$bin" "$(dirname "$desktop")" "$(dirname "$icon")"
rm -rf -- "$app"
cp -a "$here" "$app"
rm -f -- "$app/install.sh"
ln -sfn "$app/conduit" "$bin/conduit"
sed "s|^Exec=.*|Exec=$app/conduit|" "$here/com.conduit.linux.desktop" >"$desktop"
cp "$here/data/flutter_assets/assets/tray/app_icon_1024.png" "$icon" 2>/dev/null || true
command -v update-desktop-database >/dev/null && update-desktop-database "$data/applications" || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q "$data/icons/hicolor" 2>/dev/null || true

echo "Conduit installed: $app"
echo "Start it from your app menu or run: conduit"
case ":$PATH:" in *":$bin:"*) ;; *) echo "Note: $bin is not on your PATH." ;; esac
for tool in adb scrcpy; do
  command -v "$tool" >/dev/null || echo "Recommended: install '$tool' with your package manager (see README-LINUX.txt)."
done
