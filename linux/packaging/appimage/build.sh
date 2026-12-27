#!/usr/bin/env bash
# Builds the AppImage: one file that runs on any x86_64 Linux, whatever its glibc, GTK or age.
#
#   bash linux/packaging/appimage/build.sh <conduit-git-*.pkg.tar.zst> <output.AppImage>
#
# Run it as root in a clean Arch Linux container (the release workflow does), never on your own system: it
# installs packages and removes GStreamer plugins. The method is pkgforge's "Anylinux" AppImage (sharun): it packs
# glibc and the dynamic linker too, so nothing of the host's libraries is needed. Graphics drivers are not packed,
# they belong to the host's kernel; without a usable one GTK draws in software.
#
# From the host still: fusermount3 (the phone files folder; it has to be setuid) and a notification server.
set -euo pipefail

[[ $# == 2 && -f $1 ]] || { sed -n '4p' "${BASH_SOURCE[0]}"; exit 2; }
[[ $(id -u) == 0 && -f /etc/arch-release ]] || { echo "Run this as root in an Arch Linux container." >&2; exit 1; }
pkg="$(realpath "$1")"
out="$(realpath -m "$2")"

# Pinned: the script itself checks the sha256 of everything it downloads (sharun, runtime, appimagetool).
rev=de665cabb405dcbd7bea69933696d332d88fb641
sum=262b260e78d9636ba48a4d932048c669e433d21be23a0b1dbb884ae561380ec6

pacman -Syu --noconfirm --needed wget patchelf strace xorg-server-xvfb binutils zsync dbus \
    adwaita-icon-theme librsvg gtk4 libadwaita scrcpy android-tools wl-clipboard xclip
pacman -U --noconfirm "$pkg"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
cd "$work"
# The first address refuses GitHub's own machines now and then. The checksum below makes the second one as good.
for from in "https://raw.githubusercontent.com/pkgforge-dev/Anylinux-AppImages/$rev" \
    "https://cdn.jsdelivr.net/gh/pkgforge-dev/Anylinux-AppImages@$rev"; do
    wget -nv --tries=4 --waitretry=10 --retry-on-http-error=429,500,502,503,504 \
        -O quick-sharun "$from/useful-tools/quick-sharun.sh" && break
done
echo "$sum  quick-sharun" | sha256sum -c -
chmod +x quick-sharun

export CI=true                      # lets it drop GStreamer plugins nobody needs (this is a container)
export ARCH=x86_64
export DESKTOP=/usr/share/applications/io.conduit.Conduit.desktop
export ICON=/usr/share/icons/hicolor/256x256/apps/io.conduit.Conduit.png
export MAIN_BIN=conduit
export USE_HOST_DRIVERS=1 DEPLOY_GSTREAMER=1 DEPLOY_PULSE=1
OUTNAME="$(basename "$out")"
VERSION="$(pacman -Q conduit-git | cut -d' ' -f2)"
export OUTPATH="$work/out" OUTNAME VERSION

./quick-sharun /usr/bin/conduit /usr/bin/adb /usr/bin/scrcpy /usr/bin/wl-copy /usr/bin/wl-paste /usr/bin/xclip \
    /usr/share/conduit /usr/share/scrcpy
# quick-sharun points /usr/share at a link in /tmp, which on a shared computer may belong to someone else.
# shellcheck disable=SC2016  # sharun expands it at start
echo 'CONDUIT_FONT_DIR=${SHARUN_DIR}/share/conduit/fonts' >>AppDir/.env
# What is found here goes onto the user's phone, so it must never come from that link (first_steps.rs, phone_app).
# shellcheck disable=SC2016
echo 'CONDUIT_PHONE_APP=${SHARUN_DIR}/share/conduit/Conduit-Companion.apk' >>AppDir/.env
./quick-sharun --make-appimage
install -Dm755 "$OUTPATH/$OUTNAME" "$out"
ls -lh "$out"
