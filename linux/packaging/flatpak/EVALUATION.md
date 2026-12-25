# Flatpak evaluation (phase L5)

Verdict: **Flatpak is unsuitable as the primary distribution channel for Conduit.** The native packages (Arch
PKGBUILD, Fedora spec, Debian package) stay the supported route. `io.conduit.Conduit.yml` next to this file is an
experimental manifest for local builds only. It has never been submitted to Flathub, and it shouldn't be in its
current form.

## Why it doesn't fit

| Need | What Flatpak allows | Consequence |
|---|---|---|
| **adb over USB** (the primary channel) | Raw USB access to `/dev/bus/usb` needs `--device=all`. Flatpak 1.15.11+ also has `--device=usb`, which is narrower, but older hosts don't support it and it still grants raw access to every USB device. The host's udev rules (`android-udev`, `android-sdk-platform-tools-common`) still have to be installed outside the sandbox. | The single most important feature needs the broadest device hole Flatpak has. With `--device=all` the sandbox adds little: the app can reach every device node, including the other ADB devices that Conduit's hard rules say it must never address. Conduit's serial filter still protects them, but that's the same protection the native packages give. |
| **adb server** | `--share=network` shares the host network namespace, so the sandboxed `adb` and a host `adb` (Android Studio, Shizuku pairing) both use `127.0.0.1:5037`. | Version skew between the bundled adb and the host adb makes the two servers kill and restart each other (`adb server version (41) doesn't match this client`). Users who already run adb on the host get flaky connections. |
| **adb and scrcpy binaries** | Neither is in the GNOME or freedesktop runtime. They must be built in the manifest: adb needs protobuf, abseil, brotli, lz4, zstd and libusb; scrcpy needs ffmpeg, SDL2 and a prebuilt server jar. | That's a large, security-relevant build to maintain and update, which duplicates what every distro already packages. Google's prebuilt platform-tools can't be redistributed on Flathub. |
| **FUSE mount** of the phone's storage | `/dev/fuse` is reachable with `--device=all`, but `fusermount3` is setuid on the host and isn't usable inside the sandbox, and a mount made inside the app's mount namespace is invisible to the host file manager. | The Files-in-your-file-manager feature doesn't work. The app's honest fallback (the loopback WebDAV URL for Nautilus or Dolphin) still works, because WebDAV binds `127.0.0.1` in the shared network namespace. |
| **Phone camera as a webcam** (`v4l2loopback`) | Needs `--device=all` (there is no portal for v4l2 output). | Works only with the same broad hole. |
| **Clipboard sync** | `wl-paste --watch` needs the Wayland socket (granted) and a bundled `wl-clipboard`. X11 sessions need a bundled `xclip`. | Works, but adds modules. |
| **PC Mode on Hyprland** | The Hyprland IPC socket is under `$XDG_RUNTIME_DIR/hypr`, so it needs `--filesystem=xdg-run/hypr`. | Works with an extra hole. |
| **Start at login** | The app copies a desktop file to `~/.config/autostart`. Flatpak apps should use the Background portal (`org.freedesktop.portal.Background.RequestBackground`) instead. | The app would need code changes. The native app doesn't need the portal. |
| **Notifications, Secret Service, tray** | D-Bus `--talk-name` for `org.freedesktop.Notifications`, `org.freedesktop.secrets` and `org.kde.StatusNotifierWatcher`, plus `--own-name=org.kde.StatusNotifierItem-*`. | Fine. These are the ordinary, reviewable permissions. |
| **Privacy rules** | Flatpak doesn't change them: no telemetry and no network beyond the phone either way. `--share=network` is all-or-nothing, so the sandbox can't enforce "phone only". | No gain over the native packages. |

Flathub's review guidelines discourage `--device=all` combined with `--share=network` for an app whose main job
is talking to hardware. A submission would need a strong justification, and the result would be a sandbox in
name only.

## When Flatpak could make sense

- A **Wi-Fi-only** build: no adb, no scrcpy, no FUSE and no camera, just the encrypted paired link for alerts,
  clipboard and files (WebDAV). That needs `--share=network` and the D-Bus names only, with no device access, and
  it's a real sandbox. The app would need a "no adb" mode that hides USB pairing and the scrcpy features, which
  doesn't exist yet. Pairing would then have to start from the QR code.
- If a USB portal that hands out a single device's file descriptor (as the `org.freedesktop.portal.Usb` work
  proposes) becomes widespread, and adb can use a passed-in libusb fd, `--device=all` could go. Neither is true
  today.

## The experimental manifest

`io.conduit.Conduit.yml` builds wl-clipboard, protobuf, adb (the standalone `nmeum/android-tools` CMake build),
scrcpy (with the upstream prebuilt server) and Conduit itself on `org.gnome.Platform` 49 with the
`rust-stable` SDK extension. Conduit builds offline from the vendored crate tarball made by
`linux/scripts/vendor-crates.sh`.

Status and known gaps:

- **Not built yet.** `flatpak` and `flatpak-builder` weren't installed on the machine where this was written, so the
  manifest is unverified. The helper modules are pinned by tag only and two archives have no `sha256` yet, which
  `flatpak-builder` rejects until it's filled in.
- The protobuf and abseil versions need to match what the chosen `android-tools` release expects.
- Fonts are installed to `/app/share/conduit/fonts` and found through `CONDUIT_FONT_DIR`, which is set in
  `finish-args`.
- The FUSE mount doesn't work (see above). The app reports that honestly and shows the WebDAV address.
- *Start at login* writes to `~/.config/autostart` from inside the sandbox, which the sandbox doesn't allow. It
  needs the Background portal.

Recommendation: keep the native packages as the only supported channel. Revisit Flatpak only for a Wi-Fi-only
variant, or once a per-device USB portal works with adb.
