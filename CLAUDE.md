# CLAUDE.md: Conduit v2

## What this is

Conduit v2 is a local-first, zero-account, zero-telemetry continuity suite: a macOS menu-bar app plus an Android
companion that together give Vivo Office Kit-style usability (notifications, clipboard, files in Finder, phone
mirroring, a DeX-style PC Mode, app windows, camera) with developer-grade ADB utilities underneath. Everything
runs between the user's own Mac and phone over USB (`adb forward`) or an encrypted, paired Wi-Fi link. Nothing
talks to a server. Never write "AndroLaunch" in any user-facing string, UI or doc.

Deep reference (feature inventory, protocol, bugs, baselines, the approved optimization plan, next steps):
**`docs/HANDOFF.md`**. Read it before non-trivial work. Device serials, hardware and network specifics live in
`CLAUDE.local.md` (git-ignored). Phase 0 measurements: `docs/perf/baseline-2026-12-05.md`. OriginOS 6 probe
results and PC Mode gates: `scripts/probes/results/V2437-OriginOS6.md` (git-ignored, local only). `AGENTS.md` mirrors these rules for
other agents. `.kiro/steering/*.md` is legacy and partly stale; where it disagrees with this file, this file wins.

## Architecture (3 layers)

| Layer | Path | Notes |
|---|---|---|
| Rust core | `crates/` (Cargo workspace, edition 2021) | `conduit-protocol` (12-byte frames, v3 P-256 PFS handshake, ChaCha20-Poly1305 AEAD, pairing, every RPC codec), `conduit-transport` (tunnel state machine, USB-first/LAN failover, adb hooks, ADB bridge, per-session feeds, `sys.lan`), `conduit-vfs` (path jail, 2 s cache, transfers), `conduit-webdav` (loopback WebDAV Class 2 for Finder), `conduit-ffi` (UniFFI 0.33 proc-macro bindings, `examples/rtt_probe.rs`) |
| macOS app | `macos/` | Swift 6 language mode, SwiftUI + AppKit, **deployment target macOS 13**: no `@Observable`, use `ObservableObject`. XcodeGen `project.yml` -> `Conduit.xcodeproj`; tests only in SwiftPM `Package.swift`. Links static `macos/Libs/libconduit_ffi.a`. `LSUIElement = true` (menu-bar app). |
| Android companion | `android/` | Kotlin + Jetpack Compose, package `com.conduit.companion`, compileSdk/targetSdk 35, minSdk 28. Real device: vivo V2437, **Android 16 (SDK 36) / OriginOS 6**, which runs above targetSdk; test OEM behaviour on the device, not by assumption. |

Ports: control tunnel `27777` (phone). Phone listener is `127.0.0.1:27777` by default and the wildcard
`*:27777` only when Wireless Mode is on **and** the phone is paired (behind `LanAccessGuard` + v3 auth). QR and
code pairing turn Wireless Mode on; zero-click USB pairing turns it on only if the user never turned it off. Mac-side listeners (WebDAV, ADB bridge proxy) bind `127.0.0.1` only. Bonjour service `_conduit._tcp`.

## Hard rules (non-negotiable)

**Main rule: every feature works on every Android phone (user decision, 2026-12-29).** Android 9 and newer, every
brand, stock or custom ROM. Nothing is hard-coded for one phone, brand, screen size, camera set or computer (ports are
excused): ask the phone what it is and what it can do, and decide by the answer. A brand's name only chooses words and
the settings page to open. Where Android or a phone can't do something, use the next best way, or hide the button and
say why in plain words. A feature is done when it was tried on simulated phones from Android 9 to the newest and on one
real phone; say which versions and brands were not tried.

1. **Privacy.** Zero telemetry and zero runtime network calls beyond the paired phone. Never log, print or write
   to disk notification text, OTPs, clipboard contents, file contents, session keys or Keychain payloads. Zero /
   wipe secret buffers after use (`zeroize` in Rust, `Arrays.fill` in Kotlin, `resetBytes` in Swift). Test and
   probe output may contain lengths, counts and keys of records, never content.
2. **Paired-phone-only ADB.** Never run bare `adb <cmd>` against a device. Every device-level command passes
   `-s <serial>`. Select the serial only from `adb devices -l` entries in state `device` that have `usb:` and
   `model:` fields, are not TCP/mDNS/bridge serials, and where `adb -s <s> shell pm path com.conduit.companion`
   succeeds; or use `CONDUIT_PHONE_SERIAL` / `ANDROID_SERIAL`. Zero or several matches means "no phone".
   Never fall back to plain `adb` or the first listed device. (One exception, rule 3: the paired Wireless debugging
   TLS port, only to arm or re-arm 5555 with no cable. A second one, for a new phone (user decision, 2026-12-27):
   installing the companion, only on the user's click that names the model, only when exactly one Android phone is on USB
   by the same entry rules and none with the companion is; several or none installs nothing. That click also covers, on the same
   phone (user decision, 2026-12-28): reading its brand and its two install switches, opening its Developer options, looking again
   for up to ten minutes, and showing its screen while it waits for its first PIN.) Other ADB devices (an Arduino is attached here; see
   `CLAUDE.local.md`) must never be addressed. Known gap: `AdbTarget.selector` returns `[]` when no serial is
   known, so `PairingController.runAdb` and `PhoneAppLauncher` can still run plain `adb` (plan Task 6 fixes it).
3. **Shizuku coexistence.** adbd's TCP port `5555` is **shared** with Shizuku (user decision, 2026-12-12): Wireless
   scrcpy arms adbd on `5555` (reusing it when it already listens there), never moves it to another port, and its
   disarm leaves it open. Never `adb connect <phone-ip>:5555` directly; Conduit reaches it only through the encrypted
   bridge (`127.0.0.1:<proxy>` on the Mac, `127.0.0.1:5555` on the phone). The one direct network adb connection allowed
   is the phone's paired, TLS Wireless debugging port, only to arm or re-arm 5555 with no cable (after a reboot, or with the switch on and no user Disarm): found by the serial in its
   `adb-<serial>-…` Bonjour name (after a new pairing the Mac knows no serial: then by the authenticated tunnel's own address, one serial only, with the companion installed, and the bridge must confirm it), checked against `ro.serialno`, disconnected right after (HANDOFF 10.7e). USB serial
   filters must exclude `:5555`
   and every `host:port` serial, `127.0.0.1:` bridge serials and `._adb-tls-connect._tcp` mDNS serials
   (`hooks.rs::android_usb_serials` and `valid_usb_serial`; the Swift mirror `AdbDeviceList.androidUsbSerials` is
   test-only).
4. **scrcpy focus.** Keep `ScrcpySessionManager.environment()` **removing** `SDL_MAC_BACKGROUND_APP`
   (`macos/Conduit/ScrcpySessionManager.swift` ~469-480). Setting it to `1` hides scrcpy windows and blocks
   focus. The old `.kiro` rule asking for `=1` is superseded (approved decision, 2026-12-05).
5. **Rust panics.** Never set `panic = "abort"`: UniFFI turns panics into Swift errors and tokio `JoinError`
   handling (`ffi/files.rs` `on_runtime`, `vfs/transfer.rs`, `webdav/dav/`) relies on unwinding. Library and
   daemon code has no `.unwrap()`/`.expect()` outside tests; keep it that way. Use `tokio` + `thiserror`.
6. **macOS builds.** Always pass `CODE_SIGNING_ALLOWED=NO` to `xcodebuild`. Use `scripts/run-macos.sh` to build,
   sign (Info.plist bound, "Conduit Local Dev" identity) and launch; an unsigned bundle is silently blocked by
   macOS Local Network privacy. Never run blocking `Process`/file/adb I/O on the main actor.
7. **Shell safety.** Never interpolate untrusted strings into shell commands. Use argument arrays (`Process`,
   `tokio::process::Command`, `execFile`), strict package-name and serial validation, and POSIX single-quoting
   only inside the vetted `PhoneShellCommand` builders.
8. **Phone files.** Canonicalize and jail every remote path under `/sdcard` (`conduit-vfs/src/path.rs`,
   `PathJail.kt`). Hard-block delete/rename of `/`, `/sdcard`, `/storage`, `/storage/emulated/0`.
9. **UI conventions.** Live phone alerts use non-activating `NSPanel` toasts, not `UNUserNotificationCenter`
   (which is unused). At most one window-level `NSVisualEffectView`; no nested glass or hover `scaleEffect`.
   Report missing Notification access or All Files Access honestly, with Android 15/16 Restricted Settings
   guidance; never assume `settings put secure` worked.
10. **Dependencies and scope.** No new heavy dependencies (Android: AndroidX + Compose; appcompat, Material
    Components and zxing-core already exist; Rust: no hyper/reqwest). Keep changes scoped to the requested
    slice; no unrequested refactors.
11. **Live phone tests.** Never toggle the phone's Wi-Fi, mobile data, tethering or Airplane Mode, and never reboot
    it, while the Mac reaches the internet through the phone (its hotspot, or a router the phone Ethernet-tethers:
    the phone is then hop 2). Wireless scrcpy arms the shared 5555 itself, so there is no Shizuku port to restore.
12. **Git.** Never commit, push, amend, rebase, reset or switch branches without explicit user approval. This
    checkout is a **git worktree** (branch `opt/audit-sweep`); sibling worktrees (`conduit-v2` = `master`,
    `conduit-v2-backend`, `conduit-v2-liquid`) must not be touched.

## Build, test, run (counts verified 2026-12-31 on `opt/audit-sweep`)

Gates before reporting any code change as done: Rust tests, Android tests, Swift tests, and an unsigned Xcode
build. `bash scripts/test-all.sh` runs Rust + Android (`testDebugUnitTest assembleDebug`) + FFI + xcodebuild +
the Python script tests, but **not** `swift test`.

```sh
# Rust (538 tests)
cargo test --workspace
cargo test -p conduit-ffi --example rtt_probe          # probe unit tests (6), not part of --workspace

# Rust FFI for the Mac app (writes macos/Libs, macos/ConduitFFI, macos/Conduit/Generated; all git-ignored)
bash scripts/build-rust-ffi.sh                          # universal release (aarch64 + x86_64)
bash scripts/build-rust-ffi.sh --dev                    # host arch, debug profile (fast, slow crypto)

# macOS (needs the FFI library first)
swift test --package-path macos                         # 1148 tests: 1055 Swift Testing + 93 XCTest
(cd macos && xcodegen generate)
xcodebuild -project macos/Conduit.xcodeproj -scheme Conduit -configuration Debug build CODE_SIGNING_ALLOWED=NO
bash scripts/run-macos.sh                               # Debug app + --dev FFI, signed, staged, launched
bash scripts/run-macos.sh --release                     # Release app + universal release FFI (use for perf)

# Android (JDK 17 + SDK via android-env.sh)
. scripts/android-env.sh && (cd android && ./gradlew test)           # 695 debug unit tests (testDebugUnitTest)
. scripts/android-env.sh && (cd android && ./gradlew :app:testDebugUnitTest :app:assembleDebug)
. scripts/android-env.sh && (cd android && ./gradlew :app:assembleOptimized)  # R8, debug-signed
adb -s "$CONDUIT_PHONE_SERIAL" install -r android/app/build/outputs/apk/optimized/app-optimized.apk

# Probes (resolve the phone safely; see docs/HANDOFF.md section 11). Not read-only: perf-baseline.sh sends key
# events, launches the app and resets gfxinfo; pc-mode-probe.sh writes settings and restores them.
python3 -m unittest discover -s scripts/tests          # 42 script tests (supply-chain pins, symbols, words alike on all apps)
./scripts/probes/perf-baseline.sh phone|route|sizes|android|android-service|mac <label>|transport|guided|mini
./target/release/examples/rtt_probe --selftest|--pairing-check|--auth-check
SERIAL="$CONDUIT_PHONE_SERIAL" MODE=cp4 bash scripts/probes/pc-mode-probe.sh
bash scripts/webdav-mount-check.sh
```

`scripts/build-scrcpy.sh` (called by `run-macos.sh`) clones scrcpy v5.0.1 from GitHub at build time and applies
`scripts/scrcpy-*.patch`; it falls back to Homebrew scrcpy if meson/ninja/brew are missing.
`scripts/build-adb.sh` builds the adb that releases bring (about 2 min, once); `run-macos.sh` puts it and a built
`app-optimized.apk` into the app when they are there.
The `optimized` build type is signed with the debug key (releases: the permanent key, `CONDUIT_KEYSTORE`) so it installs over a debug build without losing pairing.
`adb install` and every other device command needs `-s`; the README already uses `-s <serial>`.

## Working agreements

- State assumptions; ask before hard-to-reverse actions (deletes, installs that wipe data, phone setting changes,
  adb `tcpip`, unpair).
- Verify on the real V2437 for OEM behaviour; record new findings in `scripts/probes/results/V2437-OriginOS6.md`.
- Performance claims need numbers from the probes (`docs/perf/`), measured on Release builds.
- Current top priority and ordered next steps: `docs/HANDOFF.md` section 12.

## Linux

The Linux port (GTK4 + libadwaita app `conduit`, plan: `docs/linux/PLAN.md`, user docs: `linux/README.md`) lives
in `linux/`, a **separate Cargo workspace** (`linux/Cargo.toml`) that path-depends on `crates/`. Never add Linux
crates to the root workspace: GTK must stay out of the root `cargo test --workspace` the macOS gate runs. Build
and test the Linux workspace with `--manifest-path linux/Cargo.toml` (target dir `linux/target`). Arch Linux is
the first-class target; Fedora and Debian/Ubuntu packaging under `linux/packaging/` are drafts. libadwaita
features stay at `v1_5` or lower (Ubuntu 24.04). Every hard rule above applies on Linux unchanged.

```sh
bash linux/scripts/test-linux.sh [--clippy] [--locked]   # core + linux workspace tests + packaging lint
cargo test --manifest-path linux/Cargo.toml --workspace
bash linux/scripts/run-linux.sh [--release] [-- --hidden] # build and run the app
(cd linux/packaging/arch && makepkg -si)                   # Arch package conduit-git
bash linux/packaging/icons/generate-icons.sh               # re-render hicolor icons from branding/icon
```

CI: `.github/workflows/linux.yml` (Ubuntu 24.04 + Arch container, tests only).

## Windows

The Windows port (Flutter app `conduit_windows`, plan: `windows/docs/WINDOWS-PORT-PLAN.md`, user docs:
`windows/README.md`, rules: `windows/CLAUDE.md` and `windows/docs/SECURITY-WINDOWS.md`) lives in `windows/`. Its Rust
is a **separate Cargo workspace** (`windows/rust/Cargo.toml`: the flutter_rust_bridge layer and `conduit_host`) that
path-depends on `crates/`; never add a Windows crate to the root workspace. The UI talks only to the Dart interface
`ConduitApi` (`windows/lib/bridge/conduit_api.dart`, add-only, changelog in `windows/docs/BRIDGE-CONTRACT.md`) and
never imports generated Rust code. Changes to `crates/` for Windows are small `#[cfg(windows)]` pieces in their own
commit, signed off by both Windows developers and Pavan. Every hard rule above applies on Windows unchanged.

```powershell
cargo test --manifest-path windows/rust/Cargo.toml --workspace                                   # bridge + conduit_host
cargo check --manifest-path windows/rust/host/Cargo.toml --target x86_64-pc-windows-msvc
cd windows; flutter analyze; flutter test                                                        # UI, no Rust needed
cd windows; powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1 -Zip              # release build
```

CI: the `windows-rust` and `windows` jobs in `.github/workflows/ci.yml` (`windows-latest`, no phone).
