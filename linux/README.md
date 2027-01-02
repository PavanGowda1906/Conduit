# Conduit for Linux

Conduit for Linux is a GTK4 + libadwaita desktop app. It connects your desktop to your own Android phone over USB
(`adb forward`) or an encrypted, paired Wi-Fi link. You get notifications with quick replies, clipboard sync, phone
files in your file manager, screen mirroring, single app windows, a desktop-style PC Mode, and the phone camera as
a webcam. It's the Linux sibling of the macOS menu-bar app in `macos/`. Both use the same Android companion
(`android/`) and the same Rust core (`crates/`).

Status: **preview**. Arch Linux is the first-class target. Each release also has an `.rpm` for Fedora, a
`.deb` for Ubuntu 24.04 and newer, and an AppImage (x86-64, not signed).

## Privacy

- No account, no server, no telemetry. The app talks only to your paired phone, over USB or your local network.
- Notification text, one-time codes, clipboard contents, file contents and session keys never go into logs or
  onto disk. Secrets are wiped from memory after use.
- The pairing secret goes into the Secret Service (GNOME Keyring, KWallet or KeePassXC). If none is running, it
  goes into a file that only you can read (`0600`) under `$XDG_DATA_HOME/conduit`, and the app tells you so.
- Every ADB command addresses one validated phone (`adb -s <serial>`). Other ADB devices, such as development
  boards, are never touched. Screen over Wi-Fi (wireless scrcpy) shares TCP port 5555 with Shizuku
  and leaves it open.

## Install

Ready-made x86_64 packages for Arch, Ubuntu 24.04+/Debian 13+ and the current Fedora are on the
[Releases](https://github.com/PavanGowda1906/Conduit/releases) page, from the first release that includes the Linux
port. The sections below build them yourself.

### AppImage (any distribution)

`Conduit-Linux-<version>-x86_64.AppImage` runs on any x86_64 Linux, old or new, without installing. It brings its own
libraries, adb and scrcpy:

```sh
chmod +x Conduit-Linux-*.AppImage
./Conduit-Linux-*.AppImage
```

Three things still come from your system: the graphics driver, the udev rules for USB (see
[USB access for adb](#usb-access-for-adb)) and `fusermount3` for the phone files folder. The release workflow starts
it on Ubuntu, Debian, Fedora, Arch and Alpine before publishing. `linux/packaging/appimage/build.sh` builds it, in an
Arch Linux container.

### Arch Linux (and CachyOS, EndeavourOS, Manjaro)

```sh
git clone https://github.com/PavanGowda1906/Conduit.git
cd Conduit/linux/packaging/arch
makepkg -si
```

This builds the `conduit-git` package from the `main` branch. It installs `/usr/bin/conduit`, the desktop entry,
the AppStream metadata and the icons. Runtime dependencies: `gtk4 libadwaita android-tools scrcpy wl-clipboard
fuse3`, and for video inside the app `gstreamer gst-plugins-base gst-plugins-good gst-plugins-bad-libs gst-libav
gst-plugin-gtk4 gst-plugin-va`. Optional: `gst-plugins-bad` (no echo in calls), `xclip` (X11 clipboard), `v4l2loopback-dkms` (webcam), `gnome-keyring` or `kwallet` (secret
store), `swaync` or `mako` (notifications on Hyprland and Sway).

### Vendored crates (Fedora and Debian)

The Fedora and Debian packages build offline, as their build systems require. First vendor every crate the Linux
build needs into one tarball:

```sh
bash linux/scripts/vendor-crates.sh                # linux/target/dist/conduit-vendor-<version>.tar.xz
bash linux/scripts/vendor-crates.sh --licenses     # licence of every linked crate + the SPDX License expression
```

The tarball holds `vendor/` (from `cargo vendor --versioned-dirs`), `LICENSE.dependencies` (each crate linked into
the binary, with its licence) and `cargo-vendor.txt`. Run the script again after every `linux/Cargo.lock` change,
then update the spec's `License:` line from `--licenses` and regenerate the Debian copyright with
`bash linux/scripts/vendor-crates.sh --debian-copyright`.

The newest `rust-version` in `linux/Cargo.lock` is **1.89**. Older distro compilers can't build it.

### Fedora 40+

```sh
sudo dnf install rpm-build cargo rust cargo-rpm-macros gcc gtk4-devel libadwaita-devel fontconfig-devel \
    pango-devel gstreamer1-devel gstreamer1-plugins-base-devel desktop-file-utils libappstream-glib
sudo dnf install android-tools wl-clipboard fuse3 gstreamer1-plugins-{base,good,bad-free} gstreamer1-plugin-{libav,gtk4,openh264}
commit=$(git rev-parse HEAD)
mkdir -p ~/rpmbuild/SOURCES
git archive --prefix="Conduit-$commit/" -o ~/rpmbuild/SOURCES/"Conduit-$commit.tar.gz" HEAD
bash linux/scripts/vendor-crates.sh --out ~/rpmbuild/SOURCES
bash linux/scripts/fetch-scrcpy-server.sh ~/rpmbuild/SOURCES
rpmbuild -ba --define "commit $commit" linux/packaging/fedora/conduit.spec
sudo dnf install ~/rpmbuild/RPMS/*/conduit-0.1.0-*.rpm
```

Fedora doesn't package scrcpy. The released package has it inside (scrcpy's own build, x86-64), and so has yours with
`bash linux/scripts/fetch-scrcpy-client.sh ~` before and `--define "scrcpy_client $HOME/scrcpy"` for `rpmbuild`. Without
it App Windows and recordings are missing; Mirror, PC Mode and the camera inside the app work either way.

The spec needs no network access, so it also builds in mock, or in COPR with networking off. `%check` validates
the desktop entry and the AppStream metadata, and runs the Linux workspace tests. None of them needs a phone or a
display. The package installs the binary, the desktop entry, the autostart template, the AppStream metadata, the
icons and the bundled fonts (`/usr/share/conduit/fonts`). It installs the fonts' licences and
`LICENSE.dependencies` as `%license` files.

### Ubuntu 24.04+ and Debian 13+

```sh
sudo apt install build-essential debhelper pkgconf libgtk-4-dev libadwaita-1-dev libfontconfig-dev \
    libpango1.0-dev libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev desktop-file-utils appstream
sudo apt install gstreamer1.0-{plugins-base,plugins-good,plugins-bad,libav,gl,pulseaudio}
sudo apt install gstreamer1.0-gtk4     # Debian 13; not in Ubuntu 24.04, where video takes a slower path
sudo apt install adb wl-clipboard fuse3 scrcpy android-sdk-platform-tools-common
bash linux/scripts/vendor-crates.sh --extract       # unpacks vendor/ and LICENSE.dependencies at the repo root
bash linux/scripts/fetch-scrcpy-server.sh linux/target/dist
cp -r linux/packaging/debian debian
dpkg-buildpackage -us -uc -b
sudo apt install ../conduit_0.1.0_*.deb
```

Ubuntu 24.04's `rustc` (1.75) and Debian 13's (1.85) are older than 1.89. Use one of these:

- **Versioned toolchain**: if your release has a `rustc-1.89` / `cargo-1.89` (or newer) package, install it.
  `debian/rules` puts the newest `/usr/lib/rust-1.*/bin` first on `PATH`.
- **rustup**: `rustup default stable`, then build with `dpkg-buildpackage -us -uc -b -d`. The `-d` flag skips the
  `rustc`/`cargo` build-dependency check, so the rustup `cargo` on your `PATH` is used.

`debian/rules` stops if `vendor/` is missing, because Debian builds must not use the network. For a local,
non-archive build you can set `CONDUIT_ALLOW_NETWORK=1` to let cargo download crates. `debian/copyright` has one
stanza per vendored crate.

Ubuntu 24.04 ships scrcpy 1.25, which is too old for App Windows and recordings. The released package has scrcpy's own
build inside (x86-64), and so has yours with `bash linux/scripts/fetch-scrcpy-client.sh linux/target/dist` before
`dpkg-buildpackage`. libadwaita 1.5 (Ubuntu 24.04) is the oldest supported version.

### Flatpak (experimental, not supported)

`linux/packaging/flatpak/` holds an experimental manifest and an evaluation. Flatpak is **not** a supported
channel. adb over USB needs `--device=all`, which leaves the sandbox close to meaningless. The FUSE mount can't
work inside the sandbox, and adb and scrcpy would have to be bundled. Read
[`packaging/flatpak/EVALUATION.md`](packaging/flatpak/EVALUATION.md) for the details.

### From source, any distro

```sh
bash linux/scripts/run-linux.sh              # debug build, then run
bash linux/scripts/run-linux.sh --release    # optimized build (use for performance numbers)
bash linux/scripts/run-linux.sh -- --hidden  # start in the background (tray or notifications only)
```

Build needs Rust stable, `pkg-config`, and the GTK4 + libadwaita development files.

## Phone setup

1. Start Conduit and plug the phone in. Until a phone is paired, Home shows three steps and only asks for the next one:
   how to switch on USB debugging on this brand of phone, and then **Install on …**, which copies the companion over the
   cable. The release packages and the AppImage bring it; with a build of your own, Home shows where to download it.
2. The phone is paired by itself (*Pair Automatically over USB* in Settings), and Conduit allows on it what it needs:
   Notification access, All Files Access and the like.
3. Without a cable, install the companion on the phone, then scan the QR code or use the pairing code.
4. *Set up everything* in Settings allows the rest with one click: mirroring without a tap on the phone, and
   controlling the phone from here.
5. A phone with a broken screen: switch on *This phone's screen is broken* there. Mirror then opens by itself every time
   that phone connects.

Without USB debugging the phone app asks for each permission itself. On Android 15/16, sideloaded apps may need
**Restricted Settings** enabled first: App info, then the ⋮ menu, then *Allow restricted settings*.

If several phones are connected, set `CONDUIT_PHONE_SERIAL=<serial>` (or `ANDROID_SERIAL`). Conduit uses a phone
only when exactly one valid USB phone with the companion installed is present. It never guesses.

## Permissions and system setup

### USB access for adb

Your distro provides the udev rules that let your user reach the phone without root:

| Distro | Package |
|---|---|
| Arch | `android-udev` (or the rules in a recent systemd, which tag adb interfaces with `uaccess`) |
| Fedora | `android-tools` (ships the rules) |
| Ubuntu/Debian | `android-sdk-platform-tools-common` |

If `adb devices -l` shows the phone as `no permissions`, install that package and reconnect the cable. Home says so too
while no phone is paired.

### Phone files (FUSE)

Conduit mounts the phone's storage at `$XDG_RUNTIME_DIR/conduit/<device>` with `fusermount3` (package `fuse3`).
It needs no root and no `user_allow_other`. Without FUSE, the Files section still works, and the app says how to
install it.

### Phone camera as a webcam (v4l2loopback)

Install `v4l2loopback-dkms` (Arch, Ubuntu) or `v4l2loopback` from RPM Fusion (Fedora), then load it:

```sh
sudo modprobe v4l2loopback exclusive_caps=1 card_label="Conduit Camera"
```

To load it at every boot:

```sh
echo v4l2loopback | sudo tee /etc/modules-load.d/conduit-v4l2loopback.conf
echo 'options v4l2loopback exclusive_caps=1 card_label="Conduit Camera"' | sudo tee /etc/modprobe.d/conduit-v4l2loopback.conf
```

`exclusive_caps=1` is required: without it, browsers and Chromium-based apps don't list the device as a camera.
Conduit uses the first loopback device labelled "Conduit Camera" and reports honestly when none is loaded.

### Wireless Mode and firewalls

On the local network, Conduit finds the phone by mDNS (`_conduit._tcp`) and connects out to port 27777 on the
phone. If you run a firewall (firewalld, ufw), allow incoming mDNS (UDP 5353), or type the phone's address in
Settings.

**QR pairing needs one inbound port.** For QR pairing the phone connects *to* this computer, on TCP 27778
(a random port only if 27778 is taken). ufw and firewalld drop that by default, and the QR code then simply
expires. The QR dialog detects an active ufw/firewalld and shows the command; run it once:

```sh
sudo ufw allow 27778/tcp comment 'Conduit pairing'                                   # ufw (CachyOS, Ubuntu)
sudo firewall-cmd --permanent --add-port=27778/tcp && sudo firewall-cmd --reload    # firewalld (Fedora)
```

Pair via Code over USB needs no firewall change. The local listeners Conduit starts (loopback WebDAV, ADB bridge) bind `127.0.0.1` only.

## Look

The pages, buttons and shortcuts are those of the Mac app. In Settings > Wallpaper & Style you pick how the surfaces
look: **Pixel** (solid, the default) or **Liquid Glass**, with a slider from *Clear* to *Tinted*. Text stays readable at
every setting. On Hyprland your desktop shows through the glass, blurred; elsewhere Conduit paints your wallpaper (or
a scene of its own) behind it. Reduced motion and high contrast are respected.

Your own colours: put theme files into `~/.config/conduit/themes/`. Conduit reads the common terminal formats and
pywal's `colors.json`, and follows a file that changes. A file it can't read is listed with the reason.

## Desktop integration

Conduit is a normal window app that can also live in the background (`conduit --hidden`). "Add to this computer's apps" on the Apps page puts a phone app
into the app menu; its entry runs `conduit --open-app=<package>`. An installed copy adds
itself to the desktop's autostart (`~/.config/autostart/`) at its first start, once; *Open at Login* in Settings turns
that off for good.

Live phone alerts use your desktop's notification server (`org.freedesktop.Notifications`), with action buttons
and inline reply where the server supports them. What runs on the phone (downloads, timers, directions) has one line each on Home and in the tray menu, and never pops up. With no notification server, alerts appear as in-app toasts, and
Conduit says so. The tray icon uses StatusNotifierItem and appears only when a tray host is running.

| Desktop | Notifications | Tray |
|---|---|---|
| GNOME | built in | needs the *AppIndicator and KStatusNotifierItem Support* extension |
| KDE Plasma | built in (inline reply supported) | built in |
| Hyprland | install and autostart `swaync` (inline reply) or `mako` (`exec-once = swaync`) | `waybar` with the `tray` module |
| Sway | `swaync` or `mako` (`exec swaync`) | `waybar` with the `tray` module (swaybar's tray works too) |

The Hyprland and Sway entries are the only setup these desktops need. Without them, Conduit still runs as a
window, and alerts appear inside it.

Clipboard sync uses `wl-clipboard` (`wl-paste --watch`, `wl-copy`) on Wayland and `xclip` on X11. GNOME on Wayland
doesn't let apps watch the clipboard, so there text copied on the computer isn't sent to the phone by itself; text
from the phone still arrives.

In the Mirror and PC Mode, Ctrl+V also brings a copied picture or copied files to the app that is open on the phone, and so
does dropping files there. A picture goes into the text field if the app takes one; otherwise, and for other files, the
app's own "send to" page opens. Files are also kept in *Download/Conduit* on the phone; APK files are installed after a
question.

Remote PC shows this screen on the phone with `grim` on Hyprland and Sway, by itself on X11, and through the desktop's
own screen sharing on GNOME and KDE: that asks you first and needs `gst-plugin-pipewire` (Arch), `pipewire-gstreamer`
(Fedora) or `gstreamer1.0-pipewire` (Debian, Ubuntu). The phone's pointer and keyboard work without setup on Hyprland
and Sway. On GNOME and KDE they go through the desktop's own remote control, with no access to `/dev/uinput`: when you
turn on "Let this phone control this computer", the desktop asks once, for the pointer, the keyboard and the screen
together. Turning it off takes that back. Only a desktop without such a portal needs a writable `/dev/uinput` or ydotool.

## Continue here

*Continue here* (the tray menu, Home › More, or the search, Ctrl+K) moves the app that is open on the phone into a window on
this computer. It goes on running. Close the window, or pick *Back to phone* for the app under Apps, and it is on the phone again.
The app stays where it was, with a half-written text, on Android 14 or later and on 11. On other phones it would start
over in a window of its own, so the phone's whole screen opens here instead. It needs the cable or *Screen over Wi-Fi*. The phone has
to be unlocked. Apps that hide their page from computers, such as banks, stay on the phone.

## Calls

*Call a number* (Home › More, or type the number into the search, Ctrl+K) lets the phone dial it, with its own SIM card.
Type a name instead, and it finds people in the phone's contacts: Enter picks somebody, Enter again calls. The phone
asks you once whether it may (*Contacts for calls*, off until then). It sends only the few that fit; nothing is saved here.
It needs the cable or *Screen over Wi-Fi*. Emergency numbers have to be dialled on the phone.

While you are in a call, its card on Home and its notification have more than *End*, as far as the phone allows it:

- **Talk on this computer** takes the call to this computer's microphone and speakers, and *Back to phone* returns it.
  The phone's own microphone is off only while this computer's really arrives there. It needs Android 13 or newer.
- **Record** saves both sides to `Videos/Conduit/Conduit-Call-<time>.ogg`. The file is written as the call goes, so a
  crash loses only its last moment. It needs Android 11 or newer. In many places you must tell the other person first.
- **Microphone** and **Speaker** can be changed during the call, and in Settings before it. One that is unplugged is
  used again when it is back.

Talking here and recording need the cable or *Screen over Wi-Fi*: a small helper of Conduit's own runs on the phone through adb for as long
as the call uses it (`linux/crates/conduit-mirror/call-helper`), installs nothing and removes itself. The other
person's echo is taken out by GStreamer's `webrtcdsp`; without it (Arch: `gst-plugins-bad`) use headphones. One switch
in Settings, *Record calls, talk through this computer*, turns all of this off.

## Mouse, games and controllers

- **Game mode** (Ctrl+Alt+G, or the controller button in PC Mode's Quick Settings and beside the mirrored phone)
  locks and hides the pointer. Mouse and keyboard then act on the phone like ones plugged into it, so games turn
  the view with the mouse. Ctrl+Alt+G or Super gives the pointer back; so do losing the focus and the end of the
  stream. In PC Mode Conduit offers it when a game comes to the front, and can start it by itself for an app.
- It needs Wayland with the pointer constraints and relative pointer protocols (Hyprland, Sway, KDE Plasma,
  GNOME). In PC Mode it also needs Android 15 or newer.
- **True mouse** (off by default; Quick Settings of PC Mode, and *Mouse instead of touch* in Mirror's options). Without
  it scrcpy turns left clicks and drags into touches: dragging scrolls instead of selecting text, and Ctrl+click is
  not seen. With it Conduit runs a small helper of its own on the phone while the picture is open
  (`linux/crates/conduit-mirror/helper`, started through adb like scrcpy's server, nothing is installed). Only
  Conduit's own adb connection can reach it, and it removes itself at the end. If it can't run, the mouse works as
  before. `helper/build.sh` builds it with an Android SDK; without its jar Conduit builds without this setting.
- A **controller** connected to the computer works on the phone while the phone's picture has the keyboard. It
  appears there as an Xbox 360 controller, without rumble.

## Development

`linux/` is a **separate Cargo workspace** (`linux/Cargo.toml`). It keeps GTK out of the root
`cargo test --workspace` that macOS CI runs. It path-depends on the shared core in `crates/`.

| Path | Contents |
|---|---|
| `linux/crates/conduit-adb` | adb discovery, safe serial selection, argv runner |
| `linux/crates/conduit-scrcpy` | scrcpy presets and sessions, phone shell builders, PC Mode, App Windows, camera |
| `linux/crates/conduit-platform` | XDG paths, settings, secrets, notifications, clipboard, LAN discovery |
| `linux/crates/conduit-fuse` | phone files as a FUSE mount |
| `linux/conduit-gtk` | the `conduit` GTK4 + libadwaita app |
| `linux/packaging` | desktop entry, AppStream metadata, icons, Arch / Fedora / Debian / AppImage packaging |
| `linux/scripts` | `run-linux.sh`, `test-linux.sh` |

```sh
linux/scripts/pretend-phone/run.sh linux/scripts/pretend-phone/running.py  # what runs on the phone; menu_apps.py: phone apps in the app menu
linux/scripts/pretend-phone/run.sh linux/scripts/pretend-phone/calls.py    # a call's sound, with pretend devices; callrecord.py: recording it
bash linux/scripts/test-linux.sh             # core tests + Linux workspace tests + packaging lint
bash linux/scripts/test-linux.sh --clippy    # also clippy -D warnings on linux/
bash linux/scripts/test-linux.sh --lint-only # desktop/AppStream/icon/shell checks only
cargo test --manifest-path linux/Cargo.toml --workspace
cargo check --manifest-path linux/Cargo.toml -p conduit-gtk
bash linux/packaging/icons/generate-icons.sh # re-render icons after changing branding/icon
```

CI: `.github/workflows/linux.yml` runs the tests on Ubuntu 24.04 and in an Arch Linux container. The project
rules in [`CLAUDE.md`](../CLAUDE.md) apply unchanged on Linux.
