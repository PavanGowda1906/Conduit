#!/usr/bin/env bash
# Per-user install of the Linux app from this checkout (no root, no package manager):
#   ~/.local/bin/conduit, ~/.local/share/applications, ~/.local/share/icons/hicolor,
#   ~/.local/share/conduit/fonts. For a system package use linux/packaging/arch (makepkg -si).
#
#   bash linux/scripts/install-user.sh              # release build + install
#   bash linux/scripts/install-user.sh --no-build   # install the existing release binary
#   bash linux/scripts/install-user.sh --uninstall  # remove what this script installed (keeps settings and pairing)
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
appid=io.conduit.Conduit
bin_dir="$HOME/.local/bin"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
apps="$data/applications"
icons="$data/icons/hicolor"
fonts="$data/conduit/fonts"

refresh_caches() {
    command -v update-desktop-database >/dev/null && update-desktop-database -q "$apps" || true
    command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t -f "$icons" 2>/dev/null || true
}

if [[ "${1:-}" == "--uninstall" ]]; then
    rm -f "$bin_dir/conduit" "$apps/$appid.desktop"
    find "$icons" -name "$appid*" -type f -delete 2>/dev/null || true
    rm -rf "$fonts"
    rm -f "$data/conduit"/scrcpy-server-*
    rm -rf "$data/conduit/scrcpy"
    refresh_caches
    echo "Removed. Settings (~/.config/conduit) and pairing data were kept."
    exit 0
fi

if [[ "${1:-}" != "--no-build" ]]; then
    cargo build --release --locked --manifest-path "$repo/linux/Cargo.toml" -p conduit-gtk
fi
bin="$repo/linux/target/release/conduit"
[[ -x "$bin" ]] || { echo "No release binary at $bin" >&2; exit 1; }

install -Dm755 "$bin" "$bin_dir/conduit"

# Desktop entry with an absolute Exec, so launchers that do not see ~/.local/bin still start it.
install -d "$apps"
sed "s|^Exec=conduit|Exec=$bin_dir/conduit|" "$repo/linux/packaging/$appid.desktop" >"$apps/$appid.desktop"
chmod 644 "$apps/$appid.desktop"

while IFS= read -r -d '' icon; do
    install -Dm644 "$icon" "$icons/${icon#"$repo/linux/packaging/icons/hicolor/"}"
done < <(find "$repo/linux/packaging/icons/hicolor" -type f -print0)

install -Dm644 -t "$fonts" \
    "$repo/macos/Conduit/Resources/Fonts/MaterialSymbolsRounded.ttf" \
    "$repo/macos/Conduit/Resources/Fonts/PlusJakartaSans.ttf" \
    "$repo/linux/conduit-gtk/data/fonts/GoogleSansFlex.ttf" \
    "$repo/linux/conduit-gtk/data/fonts/GoogleSansCode.ttf" \
    "$repo/linux/conduit-gtk/data/fonts/InterVariable.ttf"

# The mirror's phone-side file. Without it (no internet) an installed scrcpy 4.0 to 5.2 does the same.
bash "$repo/linux/scripts/fetch-scrcpy-server.sh" "$data/conduit" \
    || echo "Could not get scrcpy's phone-side file: mirroring needs scrcpy 4.0 to 5.2 until you run this again." >&2
# scrcpy itself, for App windows and recordings, where the system has none.
if [ "$(uname -m)" = x86_64 ] && ! command -v scrcpy >/dev/null; then
    bash "$repo/linux/scripts/fetch-scrcpy-client.sh" "$data/conduit" \
        || echo "Could not get scrcpy: App windows and recordings need it, install it or run this again." >&2
fi

refresh_caches
echo "Installed $bin_dir/conduit. Start it from your launcher (Conduit) or run: conduit"
