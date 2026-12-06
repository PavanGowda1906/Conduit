# Conduit

Conduit is a local-first continuity suite for a computer and an Android phone: a macOS menu-bar app, Windows and
Linux apps and an Android companion. It brings the phone's notifications, clipboard, files, screen, apps and camera to
the computer, and adds developer-grade ADB utilities underneath.

- **No accounts, no telemetry, no servers.** Everything runs between your own Mac and phone, over USB
  (`adb forward`) or an encrypted, paired Wi-Fi link.
- **Private by construction.** Notification text, OTPs, clipboard and file contents never reach logs or disk;
  sensitive notifications are redacted in Rust before they reach the Mac UI.
- **Honest UI.** When Notification access, All Files Access or macOS Local Network access is missing, Conduit
  says so and explains how to grant it.

## Features

| Area | What you get |
|---|---|
| Connection | USB-first tunnel with Wi-Fi failover; QR or code pairing (P-256 ECDH, 6-digit SAS); every frame after the handshake is ChaCha20-Poly1305 encrypted; phone-side kill switches (pause / off) |
| Notifications | Live phone alerts as non-activating Mac toasts with Copy code, Reply, app actions, Open on Phone and Dismiss; an Alerts list; "Hide Sensitive Apps" |
| Clipboard | Two-way text and image sync, with echo guard; concealed pasteboard items are skipped |
| Files | Browse, upload and download phone storage; mount the phone in **Finder** over a loopback-only WebDAV server |
| Mirroring | scrcpy-based Mirror Mode with presets, bit-rate and FPS controls; Wireless scrcpy over an encrypted ADB bridge; an H.264 fallback |
| PC Mode | A DeX-style desktop on a virtual display: taskbar, app drawer, tiling layouts, window controls, Quick Settings |
| App windows | Open any phone app in its own Mac window; App Info, Uninstall and Install APK |
| Camera | The phone camera as a Mac video source, with MP4/MKV recording |
| Handoff | Screenshot and photo handoff, share sheet to Mac, send URLs and files to the phone |
| Extras | Battery and Now Playing, Ring Phone, call awareness (opt-in), Material You / Monet theming on both sides, configurable shortcuts |

The full feature inventory, protocol reference and known issues are in [`docs/HANDOFF.md`](docs/HANDOFF.md).

## Download

Prebuilt builds are on the [Releases](../../releases) page:

- **`Conduit-macOS-<version>.dmg`**: open it and drag Conduit to Applications. The app isn't notarized, so the
  first time, right-click it and choose **Open**. It runs on Apple silicon and Intel Macs with macOS 13 or later.
  Install `adb` (`brew install android-platform-tools`) and, for mirroring, `scrcpy` (`brew install scrcpy`).
- **`Conduit-Companion-<version>.apk`**: the Android companion (Android 10 or later). Install it with
  `adb -s <serial> install -r Conduit-Companion-<version>.apk`, or open it on the phone.
- **`Conduit-Setup-<version>.exe`** / **`Conduit-Windows-<version>-x64.zip`**: the Windows app (Windows 10/11
  x64), as a per-user installer or a portable folder. It is unsigned, so SmartScreen asks once (**More info >
  Run anyway**). scrcpy and adb are bundled. The Windows app is new: see
  [`windows/docs/PORTING-STATUS.md`](windows/docs/PORTING-STATUS.md) for what is done and what is still untested.
- **`Conduit-Linux-<version>-x86_64.tar.gz`**: the Linux app (GTK; Wayland or X11). Unpack it and run `./install.sh`
  (per user, no root) or `./conduit` in place. Install `adb` and `scrcpy` from your distribution. See
  [`windows/README.md`](windows/README.md#build-and-run-on-linux) and the Linux section of
  [`windows/docs/PORTING-STATUS.md`](windows/docs/PORTING-STATUS.md).
- **`SHA256SUMS.txt`**: checksums for every file.

## Repository layout

```
crates/                    Rust workspace (edition 2021)
  conduit-protocol         12-byte frames, v3 P-256 PFS handshake, AEAD, pairing, every RPC codec
  conduit-transport        tunnel state machine, USB-first / Wi-Fi failover, adb hooks, ADB bridge
  conduit-vfs              path jail, 2 s directory cache, streaming transfers
  conduit-webdav           loopback WebDAV (Class 2) server for the Finder mount
  conduit-ffi              UniFFI bindings used by the macOS app
macos/                     Swift 6 / SwiftUI + AppKit menu-bar app (macOS 13+); XcodeGen project.yml, SwiftPM tests
windows/                   Flutter + Rust (flutter_rust_bridge) Windows and Linux app on the same crates; see windows/README.md
android/                   Kotlin + Jetpack Compose companion, package com.conduit.companion (Android 10+)
scripts/                   build, run and test scripts; scripts/probes for read-only device probes
docs/                      handoff reference, performance baselines, design mock-ups
.github/workflows/         CI and release pipelines
```

## Requirements

| Platform | Needs |
|---|---|
| Rust | stable toolchain via [rustup](https://rustup.rs); targets `aarch64-apple-darwin` and `x86_64-apple-darwin` for the universal FFI library |
| macOS app | Xcode with the macOS SDK, [`xcodegen`](https://github.com/yonaskolb/XcodeGen) (`brew install xcodegen`), `adb` and optionally `scrcpy` on the PATH or in Homebrew |
| Windows app | Windows 10/11 x64, Visual Studio 2022 with the C++ desktop workload, Flutter 3.50, Rust (MSVC); see [`windows/README.md`](windows/README.md) |
| Linux app | x86_64 or aarch64, Flutter 3.50, Rust, GTK 3 / appindicator / D-Bus development packages; see [`windows/README.md`](windows/README.md#build-and-run-on-linux) |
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
builds a patched scrcpy for runtime camera rotation and falls back to Homebrew scrcpy if the build tools are
missing.

### First connection

1. Install the companion, open it, and grant Notification access and All Files Access (on Android 15/16, allow
   Restricted Settings first; the app shows how).
2. Plug the phone in with USB debugging enabled and launch Conduit on the Mac.
3. Pair from the Mac menu bar with **Pair Phone via QR** (or the pairing code). Wi-Fi needs pairing plus
   **Wireless Mode** on the phone.

## CI/CD

Both pipelines live in `.github/workflows/` and never talk to a phone.

| Workflow | Trigger | What it does |
|---|---|---|
| **CI** (`ci.yml`) | push to `main`, `windows` or `linux`, every pull request, manual | **macOS job:** Rust workspace tests, `rtt_probe` example tests, FFI build, `swift test`, unsigned `xcodebuild`. **Android job:** Gradle unit tests and the debug APK. **Windows job:** the Windows app's Rust tests, `flutter analyze`, `flutter test` and a full release build with scrcpy (`windows/scripts/build-windows.ps1`). **Linux job:** the host-service Rust tests, `flutter analyze`, `flutter test`, a release build and the tarball (`windows/scripts/build-linux.sh`) |
| **Release** (`release.yml`) | tag `v*` (for example `v2026.12.06`), manual | Builds the `optimized` APK, a universal Release `Conduit.app` (ad hoc, Info.plist bound) packed into a DMG, the Windows installer and portable zip, and the Linux tarball, and publishes them with `SHA256SUMS.txt` as a GitHub Release. Tags with a hyphen (`v2026.12.06-beta.1`) become pre-releases. A manual run builds and uploads the artifacts without publishing a release |

To cut a release:

```sh
git tag -a v2026.12.06 -m "Conduit v2026.12.06"
git push origin v2026.12.06
```

Releases are versioned by date (`vYYYY.MM.DD`); the Windows build number drops leading zeros (`2026.12.6`).

Limits of the CI-built artifacts:
- The APK is signed with the CI runner's throwaway debug key. It won't install over a locally built companion;
  uninstall that first, which drops pairing.
- The macOS app is not notarized. Right-click > Open on first launch. Because it is signed ad hoc, macOS may ask
  again for Local Network and Keychain access. The patched scrcpy helper isn't bundled, so mirroring uses
  Homebrew `scrcpy`.

## Security model

- **Phone listener:** `127.0.0.1:27777` by default. It listens on all interfaces only when the user turns on
  Wireless Mode **and** the phone is paired, behind a LAN access guard and the v3 handshake.
- **Mac listeners** (WebDAV, ADB bridge proxy) bind `127.0.0.1` only. Bonjour service: `_conduit._tcp`.
- **Keys:** the pairing key is stored in the macOS Keychain and in the Android Keystore (AES-GCM). Unpairing wipes
  both sides and revokes the ADB bridge.
- **Paths:** every remote path is canonicalized and jailed under `/sdcard`; deleting or renaming `/`, `/sdcard`,
  `/storage` or `/storage/emulated/0` is refused.
- **Shizuku coexistence:** Conduit never touches TCP port 5555. Wireless scrcpy arms adbd on a random port in
  49152-65535 instead.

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

See [`CONTRIBUTING.md`](CONTRIBUTING.md) and the [Code of Conduct](CODE_OF_CONDUCT.md). Read
[`CLAUDE.md`](CLAUDE.md) (also mirrored in [`AGENTS.md`](AGENTS.md)) before changing code: it holds the hard
rules on privacy, ADB device selection, Shizuku coexistence, Rust error handling and UI conventions. Before
calling a change done, run the Rust, Android and Swift tests and an unsigned Xcode build; CI runs the same gates
on every pull request.

## License

Conduit is free software, licensed under the [GNU General Public License v3.0](LICENSE) or (at your option) any
later version (`GPL-3.0-or-later`). You may use, study, share and modify it; if you distribute a modified
version, you must release its source under the same license.
