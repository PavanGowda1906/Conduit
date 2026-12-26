# Conduit for Linux: implementation plan

Status: in progress on branch `linux/arch-port` (2026-12-18). Target order: **Arch Linux first** (CachyOS,
Hyprland/Wayland is the reference machine), then **Fedora** and **Ubuntu/Debian**. The Android companion and the
Rust core are unchanged; Linux is a third host next to `macos/` (and the Windows bridge mentioned in
`crates/conduit-ffi/src/lib.rs`).

## 1. Principles carried over unchanged

Every hard rule in `CLAUDE.md` applies on Linux too:

- **Privacy**: zero telemetry, no network beyond the paired phone, and no notification, clipboard or file content
  in logs or on disk. Secrets are wiped after use (`zeroize`).
- **Paired-phone-only ADB**: always `adb -s <serial>`. A serial is valid only if it comes from `adb devices -l`
  in state `device`, has `usb:` and `model:`, isn't TCP, mDNS or a `127.0.0.1:` bridge, and
  `pm path com.conduit.companion` succeeds. `CONDUIT_PHONE_SERIAL` / `ANDROID_SERIAL` override. Zero or several
  matches means "no phone". There's never a fallback to plain `adb`. The Linux selector returns `None`, never
  an empty argument list, so the macOS "known gap" (`AdbTarget.selector == []`) can't exist here.
- **Shizuku**: wireless arming shares port 5555 with it: reused when open, never moved, never closed.
- **No `panic = "abort"`** and no `.unwrap()` / `.expect()` outside tests.
- **Argv only**: `std::process::Command` / `tokio::process::Command` with argument vectors, and no `sh -c` with
  interpolated strings. Phone shell strings come only from the vetted `PhoneShellCommand` builders.
- **Phone paths** are jailed under `/sdcard` by `conduit-vfs` (unchanged).
- **Honest UI**: missing Notification access, All Files Access, no notification daemon, no tray host, no FUSE,
  no v4l2loopback, no Secret Service: each one is reported as such, with no pretending.

## 2. Architecture

```
crates/                       shared Rust core (unchanged; one tiny additive accessor, see 2.2)
linux/                        separate Cargo workspace (keeps GTK out of the macOS `cargo test --workspace`)
  Cargo.toml                  workspace: path deps on ../crates/*
  crates/
    conduit-adb/              adb discovery, safe serial selection, argv runner with timeouts, device list parse
    conduit-scrcpy/           scrcpy presets + command builder, session manager (spawn, SIGINT->TERM->KILL),
                              PhoneShellCommand builders, PC Mode (freeform guard journal, display planner,
                              task list parse, tile engine), App Windows, camera (+ v4l2loopback sink), recording
    conduit-platform/         XDG paths, settings (JSON, 0600), secret store (Secret Service via D-Bus, 0600
                              file fallback), freedesktop notifications, clipboard (wl-clipboard / xclip),
                              LAN discovery (mDNS `_conduit._tcp` + endpoint ordering), capability probe
    conduit-fuse/             phone files as a FUSE mount over conduit-vfs (Finder-mount equivalent)
  conduit-gtk/                GTK4 + libadwaita app, binary `conduit`
    src/main.rs, app.rs       adw::Application, single instance, background mode (`--hidden`)
    src/client.rs             owns Arc<ConduitClient>; bridges listener callbacks into the GLib main loop
    src/tray.rs               StatusNotifierItem tray (ksni) when a tray host exists
    src/toasts.rs             live alerts: freedesktop notifications with actions/inline reply, or in-app toasts
    src/ui/                   window + sections Home, Files, Apps, Alerts, Mirror & Camera, Settings, pairing
  packaging/
    arch/PKGBUILD             first-class target
    fedora/conduit.spec       phase L5
    debian/                   phase L5
    conduit.desktop, conduit-autostart.desktop, io.conduit.Conduit.metainfo.xml, icons
  scripts/
    run-linux.sh              build + run (debug or --release)
    test-linux.sh             cargo test for the linux workspace + the core workspace
```

### 2.1 Why these choices

| Concern | macOS | Linux | Reason |
|---|---|---|---|
| Core access | UniFFI static lib + Swift bindings | `conduit-ffi` used as a plain Rust `lib` | Same API, no codegen, no FFI marshalling |
| UI | SwiftUI + AppKit | GTK4 + libadwaita (gtk4-rs) | Native on GNOME, works everywhere, all distros ship it |
| Menu bar | `NSStatusItem` | StatusNotifierItem via `ksni` (pure Rust D-Bus) | KDE, waybar, GNOME+AppIndicator; the app stays a normal window when no tray host is present (this Hyprland setup has none) |
| Alerts | non-activating `NSPanel` toasts | `org.freedesktop.Notifications` with actions and `inline-reply`, or an in-app `adw::Toast` when no daemon is running | Wayland gives clients no free positioning, so the notification server is the right floating surface |
| Secrets | Keychain | Secret Service (gnome-keyring / KWallet / KeePassXC) through `oo7`, or a 0600 file under `$XDG_DATA_HOME/conduit` (with an honest warning) | |
| Files | WebDAV + NetFS mount | FUSE mount (`fuser`) at `$XDG_RUNTIME_DIR/conduit/<device>` with a `~/Phone` style symlink, or the loopback WebDAV URL for Dolphin/Nautilus (`webdav://`) | FUSE needs no root and no gvfs |
| Clipboard | NSPasteboard poll | `wl-paste --watch` / `wl-copy` on Wayland, `xclip` on X11 (argv only) | No compositor-specific code |
| Bonjour | NWBrowser | `mdns-sd` (pure Rust) | No avahi dependency |
| Camera | scrcpy window + record | the same, **plus** `--v4l2-sink=/dev/videoN` when v4l2loopback is loaded (the phone becomes a webcam for any app) | Linux-only bonus |
| scrcpy | bundled patched build | distro `scrcpy` (Arch has 5.x). The patches are optional (runtime rotation falls back to a restart) | |
| Global hotkeys | Carbon | `org.freedesktop.portal.GlobalShortcuts` (phase L4) | Wayland-correct |
| Wireless H.264 fallback | VideoToolbox | GStreamer `avdec_h264` via gtk4 `GtkMediaStream`, or skip (phase L4) | Rarely needed now that the ADB bridge carries scrcpy |

### 2.2 Change to the shared core

`conduit-ffi` gets one non-exported, additive accessor so `conduit-fuse` can do ranged reads through the same
2 s cache as WebDAV: `impl ConduitClient { pub fn vfs_backend(&self) -> Arc<CachingVfs> }` (a plain `impl`
block, not `#[uniffi::export]`, so the Swift bindings don't change). Nothing else in `crates/` changes.

## 3. Phases

| Phase | Scope | Exit criteria |
|---|---|---|
| **L0 Scaffold** | linux workspace, crate skeletons, plan, gitignore | `cargo check` in `linux/` |
| **L1 Connect** | adb crate, secrets, settings, GTK shell, client bridge, Home (connection, battery, now playing), pairing (QR on screen + code via adb forward), Settings, tray | Pairs with the V2437 over USB and Wi-Fi, reconnects, survives replug |
| **L2 Everyday** | Alerts (notifications with reply/actions/OTP copy), clipboard auto-sync, screenshot/share handoff, Files (browse, upload/download, search) + FUSE mount, Apps catalog + launch | Daily-driver parity with Vivo Office Kit basics |
| **L3 scrcpy** | Mirror, App Windows, Camera (+ v4l2 webcam + recording), wireless ADB bridge arm/disarm, PC Mode (freeform guard, tiling, taskbar window) | Same live checks as the macOS CP4 list |
| **L4 Polish** | global shortcuts portal, theme (Monet seeds + phone palette push), wireless H.264 fallback, autostart, perf probes on Release | Probes recorded in `docs/perf/` |
| **L5 Distros** | Fedora spec (COPR), Debian/Ubuntu package, Flatpak evaluation (needs `--device=all` for adb: likely unsuitable), CI matrix | Installable packages on all three |

## 4. Dependencies per distro

| | Arch | Fedora | Ubuntu/Debian |
|---|---|---|---|
| Build | `rust gtk4 libadwaita pkgconf` | `rust cargo gtk4-devel libadwaita-devel` | `rustc cargo libgtk-4-dev libadwaita-1-dev` (Ubuntu 24.04+ for adw 1.5) |
| Runtime | `gtk4 libadwaita android-tools scrcpy wl-clipboard fuse3` | `android-tools scrcpy`(COPR) `wl-clipboard fuse3` | `adb scrcpy wl-clipboard fuse3` |
| Optional | `xclip v4l2loopback-dkms gnome-keyring\|kwallet swaync\|mako waybar` | same | same |

The minimum libadwaita feature level is `v1_5` (Ubuntu 24.04 ships 1.5).

## 5. Feature parity map (macOS file -> Linux home)

| macOS | Linux |
|---|---|
| `AdbTarget`, `AdbRunner`, `Helpers/AdbDeviceList` | `conduit-adb` |
| `Scrcpy/*`, `ScrcpySessionManager`, `Helpers/ScrcpyOutput`, `Helpers/PhoneShellCommand`, `Helpers/PhoneTasks`, `Helpers/TileEngine`, `Helpers/PcModeCore`, `Helpers/DesktopDisplayPlanner`, `FreeformSettingsGuard`, `Helpers/CameraRecording`, `AppWindowController`, `CameraController`, `CameraRecordingController`, `PhoneQuickActions`, `PhoneScreenPower`, `Helpers/PhoneSystemControls`, `Helpers/PhoneAppCommands`, `WirelessScrcpyController` + helpers | `conduit-scrcpy` |
| `SessionSecretStore`, `Helpers/PairingSecretPayload` | `conduit-platform::secrets` (same `CNDT` payload format) |
| `Helpers/DefaultsKeys`, UserDefaults | `conduit-platform::settings` |
| `LanDiscoveryController`, `Helpers/LanEndpointHelpers` | `conduit-platform::lan` |
| `ClipboardController`, `Helpers/ClipboardSync` | `conduit-platform::clipboard` |
| `FloatingToastController`, `ConduitToastPanel` | `conduit-platform::notify` + `conduit-gtk/src/toasts.rs` |
| `MountManager` | `conduit-fuse` + `conduit-gtk` Files section |
| `AppDelegate`, `AppEnvironment`, `TunnelModel`, stores | `conduit-gtk/src/{app,client,state}.rs` |
| `UI/*` | `conduit-gtk/src/ui/*` |

## 6. Testing

- `cargo test` in `linux/` (pure-logic crates are unit-tested without a device: serial filtering, scrcpy argv,
  shell builders, tile math, payload codec, endpoint ordering, settings round trip).
- `cargo test --workspace` at the root stays green (core untouched except the accessor).
- Live checks on the V2437 with `CONDUIT_PHONE_SERIAL`; record OEM findings in
  `scripts/probes/results/V2437-OriginOS6.md`.
- `bash linux/scripts/test-linux.sh` runs both workspaces.
