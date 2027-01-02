# Conduit v2

Conduit is a local-first continuity suite for a computer and an Android phone. It brings the phone's notifications,
clipboard, files, screen, apps and camera to the desktop, and adds developer-grade ADB utilities underneath. There is an
app for the **Mac** (menu bar, SwiftUI) and one for **Linux** (GTK4 + libadwaita, preview; see [Linux](#linux)) with the
same pages, controls and shortcuts, and one for **Windows** is in development (Flutter; see [Windows](#windows)). All use
the same Android companion and the same Rust core.

- **No accounts, no telemetry, no servers.** Everything runs between your own computer and phone, over USB
  (`adb forward`) or an encrypted, paired Wi-Fi link.
- **Private by construction.** Notification text, OTPs, clipboard and file contents never reach logs or disk;
  sensitive notifications are redacted in Rust before they reach the app.
- **Honest UI.** When Notification access, All Files Access or macOS Local Network access is missing, Conduit
  says so and explains how to grant it.

## Features

| Area | What you get |
|---|---|
| Connection | USB-first tunnel with Wi-Fi failover; pairing by plugging the phone in, by QR or by code (P-256 ECDH, 6-digit SAS); several phones with a switch; every frame after the handshake is ChaCha20-Poly1305 encrypted; phone-side kill switches (pause / off) |
| Notifications | Live phone alerts with Copy code, Reply, app actions, Open on Phone and Dismiss; an Alerts list with search, muting and earlier alerts; "Hide Sensitive Apps" |
| Clipboard | Two-way text and image sync, with echo guard; what a password manager hides is skipped; Recent Clips of the last hour, in memory only |
| Paste and drop into the phone | Copy a file or take a screenshot on the computer, then press ⌘V (Ctrl+V) in the Mirror, PC Mode or an app window, or drop files on it: the app that is open there gets them |
| Files | Browse, search, upload and download, several files or whole folders at once; the phone as a disk in **Finder** (loopback-only WebDAV) or in the Linux file manager (FUSE) |
| Mirroring | scrcpy-based Mirror Mode with presets, bit-rate and FPS controls; recording; the phone's own screen can stay dark, or be broken: then Mirror opens by itself whenever that phone connects; Game mode and game controllers; Screen over Wi-Fi: wireless scrcpy over an encrypted ADB bridge; an H.264 fallback |
| PC Mode | A DeX-style desktop on a virtual display: taskbar, app drawer, tiling layouts, window controls, Quick Settings |
| App windows | Open any phone app in its own window; app details, pins, Force Stop, Clear Cache, Uninstall and Install APK |
| Camera | The phone camera in a window, with MP4/MKV recording; on Linux also as a webcam (v4l2loopback) |
| Handoff | Screenshot and photo handoff, share sheet to the computer, send URLs and files to the phone |
| Control the computer | The phone as touchpad, keyboard, media remote and screen of the computer; off until you allow it for that phone |
| Extras | Now Playing with artwork and the player's own buttons, the phone's sound on the computer without mirroring, Ring phone, call awareness (opt-in), calling a number typed on the computer, a search for everything (⌘K, Ctrl+K), configurable shortcuts |
| Look | **Pixel** (solid, the default) or **Liquid Glass** with a slider from Clear to Tinted; Material You / Monet colours on both sides, terminal themes and your own |

The full feature inventory, protocol reference and known issues are in [`docs/HANDOFF.md`](docs/HANDOFF.md).

## Download

Prebuilt builds are on the [Releases](../../releases) page:

**On a Mac this is all you need:** download the DMG, open Conduit, plug in the phone and follow the three steps it
shows. Conduit puts its app on the phone, pairs it and allows what it needs.

- **`Conduit-macOS-<version>.dmg`**: open it and drag Conduit to Applications. It runs on Apple silicon and Intel
  Macs with macOS 13 or later. Mirroring, `adb` and the phone app are inside; if this Mac has its own `adb`, Conduit
  uses that one.

  The app is signed ad hoc and isn't notarized, so macOS blocks the first start:

  ![Opening Conduit the first time: drag it to Applications and open it, click Done; click Open Anyway in System Settings under Privacy & Security; confirm](docs/images/open-conduit.png)

  On **macOS 13 and 14**, Control-click (or right-click) Conduit in Applications, choose **Open**, then **Open**
  again in the dialog.

  Check the DMG against `SHA256SUMS.txt` first (`shasum -a 256 Conduit-macOS-<version>.dmg`). Because the
  signature is ad hoc, macOS may ask again for Local Network and Keychain access after you install a new version.
- **`Conduit-Companion-<version>.apk`**: the Android companion (Android 9 or later), for setting up without a cable:
  open it on the phone, or `adb -s <serial> install -r Conduit-Companion-<version>.apk`.
- **`Conduit-Linux-…`** (preview, x86_64, from the first release that includes the Linux port): see [Linux](#linux).
  - `.AppImage`: any distribution, nothing to install (`chmod +x <file>`, then start it)
  - `.pkg.tar.zst`: Arch (`sudo pacman -U <file>`)
  - `.deb`: Ubuntu 24.04+ and Debian 13+ (`sudo apt install ./<file>`)
  - `.rpm`: the current Fedora (`sudo dnf install ./<file>`)
- **`SHA256SUMS.txt`**: checksums for all files.

## Repository layout

```
crates/                    Rust workspace (edition 2021)
  conduit-protocol         12-byte frames, v3 P-256 PFS handshake, AEAD, pairing, every RPC codec
  conduit-transport        tunnel state machine, USB-first / Wi-Fi failover, adb hooks, ADB bridge
  conduit-vfs              path jail, 2 s directory cache, streaming transfers
  conduit-webdav           loopback WebDAV (Class 2) server for the Finder mount
  conduit-ffi              UniFFI bindings used by the macOS app
macos/                     Swift 6 / SwiftUI + AppKit menu-bar app (macOS 13+); XcodeGen project.yml, SwiftPM tests
android/                   Kotlin + Jetpack Compose companion, package com.conduit.companion (Android 9+)
linux/                     Linux app: a separate Cargo workspace (GTK4 + libadwaita app `conduit`, adb/scrcpy/FUSE crates,
                           packaging for Arch, Fedora, Debian); path-depends on crates/
windows/                   Windows app, in development: Flutter UI over a separate Cargo workspace (windows/rust); path-depends on crates/
scripts/                   build, run and test scripts; scripts/probes for device probes (mostly passive; see each header)
docs/                      handoff reference, performance baselines, design mock-ups
.github/workflows/         CI and release pipelines
```

## Requirements

| Platform | Needs |
|---|---|
| Rust | stable toolchain via [rustup](https://rustup.rs); targets `aarch64-apple-darwin` and `x86_64-apple-darwin` for the universal FFI library |
| macOS app | Xcode with the macOS SDK, [`xcodegen`](https://github.com/yonaskolb/XcodeGen) (`brew install xcodegen`), `adb` and optionally `scrcpy` on the PATH or in Homebrew |
| Linux app | Rust stable, `pkg-config`, GTK 4 and libadwaita (1.5 or newer) development files; at run time `adb`, `scrcpy`, `wl-clipboard` (or `xclip` on X11) and `fuse3`. Per-distro packages: [`linux/README.md`](linux/README.md) |
| Android | JDK 17 and an Android SDK with `platforms;android-35` and `build-tools;35.0.0` (`android/local.properties` holds `sdk.dir`, git-ignored). `scripts/android-env.sh` finds both on macOS |

## Build and test

```sh
# Rust
cargo test --workspace
cargo test -p conduit-ffi --example rtt_probe            # probe unit tests (not part of --workspace)

# Rust FFI for the Mac app (writes macos/Libs, macos/ConduitFFI, macos/Conduit/Generated; all git-ignored)
bash scripts/build-rust-ffi.sh                            # universal release library
bash scripts/build-rust-ffi.sh --dev                      # host arch, debug profile (fast iteration)

# macOS (needs the FFI library first)
swift test --package-path macos
(cd macos && xcodegen generate)
xcodebuild -project macos/Conduit.xcodeproj -scheme Conduit -configuration Debug build CODE_SIGNING_ALLOWED=NO

# Android
. scripts/android-env.sh && (cd android && ./gradlew :app:testDebugUnitTest :app:assembleDebug)

# Rust + Android + FFI + xcodebuild in one go (does not run `swift test`)
bash scripts/test-all.sh
```

### Run on your own devices

```sh
bash scripts/run-macos.sh             # Debug app: builds, signs, stages to macos/.build/Conduit.app, launches
bash scripts/run-macos.sh --release   # Release app with the universal FFI (use this for performance work)

# Android: the `optimized` build type is release code (R8, AOT Compose) signed with your local debug key,
# so it installs over a debug build without losing pairing.
. scripts/android-env.sh && (cd android && ./gradlew :app:assembleOptimized)
adb -s <serial> install -r android/app/build/outputs/apk/optimized/app-optimized.apk
```

Always address the phone with `adb -s <serial>` (or set `CONDUIT_PHONE_SERIAL`): plain `adb` can hit the wrong
device when more than one is attached.

`run-macos.sh` signs the bundle with Info.plist bound (a "Conduit Local Dev" or Apple Development identity if you
have one, otherwise ad hoc). An app built with `CODE_SIGNING_ALLOWED=NO` and not re-signed is silently blocked by
macOS Local Network privacy, so Wi-Fi connections fail. `scripts/build-scrcpy.sh` (called by `run-macos.sh`)
builds a patched scrcpy for runtime camera rotation from a pinned upstream commit and bundles the
`scrcpy-server` only if its SHA-256 matches the pinned release asset; it falls back to Homebrew scrcpy if the
build tools are missing, and stops with an error on a commit or checksum mismatch. Releases use its
`--standalone` build, which has its libraries (SDL, FFmpeg, dav1d, libusb) linked in; their licences and those of
scrcpy are in `Conduit.app/Contents/Resources/scrcpy-licenses`.

### First connection

1. Open Conduit on the Mac. Until a phone is paired, Home shows three steps and only asks for the next one: it says how
   to switch on USB debugging on the plugged-in phone's brand, installs the companion with one click
   (**Install on …**), and pairs by itself. The companion gets the permissions that adb may grant.
2. On Linux it is the same guide (preview).
3. Without a cable, install the companion on the phone, choose **Pair a phone** on the computer (a QR code or a typed code) and allow
   Notification access and All Files Access on the phone (on Android 15/16, allow Restricted Settings first; the app
   shows how). Wi-Fi needs pairing plus **Wireless Mode** on the phone.

## CI/CD

Both pipelines live in `.github/workflows/` and never talk to a phone.

| Workflow | Trigger | What it does |
|---|---|---|
| **CI** (`ci.yml`) | push to `main`, every pull request, manual | **macOS job:** Rust workspace tests, `rtt_probe` example tests, FFI build, `swift test`, unsigned `xcodebuild`. **Android job:** Gradle unit tests and the debug APK. **Windows jobs** (also on push to `windows`): Rust tests, `flutter analyze`, `flutter test` and the portable zip |
| **Linux** (`linux.yml`) | push to `main` and pull requests that touch `crates/`, the root Cargo files, `linux/` or the workflow; manual | Ubuntu 24.04 and an Arch Linux container: `bash linux/scripts/test-linux.sh --locked` (core tests, Linux workspace tests, packaging lint). The Arch job also checks the `PKGBUILD` metadata. Tests only, nothing is published |
| **Release** (`release.yml`) | push to `main` (not for docs-only pushes or a subject with `[skip release]`), manual | Builds the `optimized` APK, a universal Release `Conduit.app` (ad hoc, Info.plist bound) in a DMG, and the Linux packages (Arch, Ubuntu/Debian, Fedora), and publishes them with `SHA256SUMS.txt` as a GitHub Release tagged with the date. A manual run on another branch builds and uploads the artifacts without publishing a release |

Every action is pinned to a full commit SHA (the tag is in a trailing comment), release jobs restore no Rust or
Gradle cache, and the Gradle wrapper checks the distribution's SHA-256. To bump an action, resolve the new tag
with `git ls-remote https://github.com/<owner>/<repo> 'refs/tags/<tag>*'` and use the peeled `^{}` commit when
there is one.

To cut a release (tag a commit that is already on `main`; the workflow refuses other tags):

```sh
git tag -a v0.2.0 -m "Conduit v0.2.0"
git push origin v0.2.0
```

Limits of the CI-built artifacts:
- The APK is signed with one permanent key, kept in the repository secrets `ANDROID_KEYSTORE_BASE64` and
  `ANDROID_KEYSTORE_PASSWORD`, so each release installs over the one before; without the secrets the workflow refuses to
  publish. It won't install over a locally built companion or a release up to v2026.12.27: uninstall that first, which
  drops pairing.
- The macOS app is not notarized. First launch: see [Download](#download) (Privacy & Security > Open Anyway on
  macOS 15 and later). Because it is signed ad hoc, macOS may ask again for Local Network and Keychain access.

## Linux

Conduit for Linux (`linux/`, preview) is a GTK4 + libadwaita app with the same companion, protocol and privacy
rules as the Mac app. Arch Linux (Hyprland on Wayland) is the reference system; every release
also has packages for Fedora and Ubuntu/Debian and an AppImage, all for x86-64. On Linux, alerts go to your notification server (`org.freedesktop.Notifications`, with actions and
inline reply) or appear in the window, phone files mount through FUSE at `$XDG_RUNTIME_DIR/conduit/<device>`,
the pairing secret lives in the Secret Service (or a `0600` file, with a warning), the tray icon appears only when a
StatusNotifierItem host is running, and the phone camera can also be a webcam through v4l2loopback.

```sh
bash linux/scripts/test-linux.sh                 # core tests + Linux workspace tests + packaging lint
bash linux/scripts/test-linux.sh --clippy        # also clippy -D warnings on linux/
bash linux/scripts/run-linux.sh                  # debug build, then run `conduit`
bash linux/scripts/run-linux.sh --release        # optimized build (use for performance numbers)
(cd linux/packaging/arch && makepkg -si)         # Arch package conduit-git (builds the main branch)
bash linux/scripts/probes/phone-serial.sh        # prints the one safe phone serial, or fails (exit 1 none, 2 several)
```

| Document | Contents |
|---|---|
| [`linux/README.md`](linux/README.md) | install per distro, phone setup, udev, FUSE, v4l2loopback, desktop integration |
| [`docs/linux/PLAN.md`](docs/linux/PLAN.md) | architecture, crates, phases L0-L5, dependencies per distro |
| [`docs/linux/DESIGN.md`](docs/linux/DESIGN.md) | the Linux design system (glass modes, tokens, components) |
| [`docs/linux/TESTING.md`](docs/linux/TESTING.md) | automated gates, live checks on the phone, Fedora/Ubuntu VM steps, perf probe |
| [`docs/linux/STATUS.md`](docs/linux/STATUS.md) | feature parity with macOS: implemented, live-verified, gaps |

## Windows

Conduit for Windows (`windows/`, in development, not released yet) is a Flutter app over the same Rust core, with the
same companion, protocol and privacy rules as the Mac app. Windows 11 x64 is the target; Windows 10 22H2 is best effort.
Build it, run its demo without a phone and see its rules in [`windows/README.md`](windows/README.md).

## Security model

- **Phone listener:** `127.0.0.1:27777` by default. It listens on all interfaces only when the user turns on
  Wireless Mode **and** the phone is paired, behind a LAN access guard and the v3 handshake.
- **Mac listeners** (WebDAV, ADB bridge proxy) and the Linux ADB bridge proxy bind `127.0.0.1` only. Bonjour service: `_conduit._tcp`.
- **Keys:** the pairing key is stored in the macOS Keychain (on Linux: the Secret Service, or a `0600` file with a
  warning when none is running) and in the Android Keystore (AES-GCM). Unpairing wipes
  both sides and revokes the ADB bridge.
- **Paths:** every remote path is canonicalized and jailed under `/sdcard`; deleting or renaming `/`, `/sdcard`,
  `/storage` or `/storage/emulated/0` is refused.
- **Shizuku coexistence:** Screen over Wi-Fi turns on adb's TCP port 5555 on the phone, the one Shizuku uses too, and never
  another. Conduit reaches it only through its encrypted connection, and turning the feature off leaves the port open.

Wire header (12 bytes, little-endian): `magic u16 | flags u8 | kind u8 | stream_id u32 | payload_len u32`.
Handshake, RPC methods and push topics: [`docs/HANDOFF.md`](docs/HANDOFF.md) section 6.

## Finder mount notes

- Every WebDAV request needs HTTP Basic auth: user `conduit`, password a random 32-byte token generated each time
  the server starts, compared in constant time. Requests with an `Origin` header or a non-loopback `Host` are
  rejected, which blocks browsers and DNS rebinding.
- The app mounts in-process with `NetFSMountURLSync` (credentials in memory, never in an argv) at
  `/Volumes/<device>`, and ejects 2 s after the tunnel drops and on quit. Finder metadata (`.DS_Store`, `._*`,
  ...) stays in a 16 MiB in-memory store and never reaches the phone.
- Free space is **not** reported to macOS's WebDAV client, on purpose. If the pre-mount quota `PROPFIND` returns a
  size, the webdav kext calls back into `webdavfs_agent` while that agent is blocked in `mount(2)`, and every mount
  stalls for about 90 s. So `WebDAVFS/...` clients get quota properties as 404 (Finder shows `--` available);
  other clients still get RFC 4331 quotas, and the app reads real capacity via `vfs_storage_summary`.
- `bash scripts/webdav-mount-check.sh` mounts an in-memory mock phone through NetFS exactly like the app and checks
  mount time, auth, read/write, volume name and a clean unmount. `CONDUIT_MOCK_TUNNEL=1` runs it through the real
  tunnel stack.

## Contributing

Read [`CLAUDE.md`](CLAUDE.md) (also mirrored in [`AGENTS.md`](AGENTS.md)) before changing code: it holds the hard
rules on privacy, ADB device selection, Shizuku coexistence, Rust error handling and UI conventions. Before
calling a change done, run the Rust, Android and Swift tests and an unsigned Xcode build; CI runs the same gates
on every pull request.

## License

Conduit is free software, licensed under the [GNU General Public License v3.0](LICENSE) or (at your option) any
later version (`GPL-3.0-or-later`). You may use, study, share and modify it; if you distribute a modified
version, you must release its source under the same license.
