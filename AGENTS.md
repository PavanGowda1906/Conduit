# AGENTS.md: Conduit v2 guide for coding agents

This file is the agent-neutral version of `CLAUDE.md`. The two must never disagree; if you change a rule in one,
change it in the other. Full history, feature inventory, bug register, baselines and the approved plan:
`docs/HANDOFF.md`. Personal device and network values are in the git-ignored `CLAUDE.local.md` (Claude Code) and
must never be committed. `.kiro/steering/*.md` is legacy: `docs/HANDOFF.md` section 13 lists where it is stale.

## Product

Local-first, zero-account, zero-telemetry macOS + Android continuity suite (Vivo Office Kit-style usability plus
developer ADB utilities). macOS menu-bar app + Android companion `com.conduit.companion`, connected over USB
(`adb forward tcp:27777 tcp:27777`) or an encrypted, paired Wi-Fi link. Never write "AndroLaunch" anywhere
user-facing.

## Repository layout

```
Cargo.toml                    Rust workspace (release profile: lto = true, codegen-units = 1)
crates/conduit-protocol       frames, v3 PFS auth, AEAD, pairing, RPC/push codecs, golden testdata/*.hex
crates/conduit-transport      TransportHandle: tunnel state machine, USB-first + LAN failover, adb hooks,
                              ADB bridge, media queue, clipboard agent, notification/telemetry/handoff feeds
crates/conduit-vfs            VfsBackend, path jail, CachingVfs (2 s), download/upload, TransferHistory
crates/conduit-webdav         loopback WebDAV Class 2 server for the Finder mount (+ examples/mock_server.rs)
crates/conduit-ffi            UniFFI 0.33 exports (ConduitClient, listeners); examples/rtt_probe.rs (Phase 0)
macos/                        XcodeGen project.yml, Package.swift (tests), Conduit/ sources, Tests/
android/                      Gradle: app/ (Kotlin + Compose), hidden-stubs/ (compile-only IContentProvider)
scripts/                      build-rust-ffi.sh, build-scrcpy.sh (+3 patches), run-macos.sh, android-env.sh,
                              test-all.sh, build-android-symbols.py, import-ghostty-themes.py,
                              webdav-mount-check.{sh,swift}, probes/pc-mode-probe.sh, probes/perf-baseline.sh
scripts/probes/results/       V2437-OriginOS6.md (OEM probe results, PC Mode gates) and perf-* run folders (git-ignored, local only)
docs/HANDOFF.md               master reference; docs/perf/baseline-2026-12-05.md (Phase 0 numbers)
```

Platform targets: macOS 13 deployment target (so `ObservableObject`, never `@Observable`), Swift 6 language mode;
Android compile/target SDK 35, min SDK 28, real device Android 16 (SDK 36) / OriginOS 6.

## Invariants (must hold in every change)

- **Main rule: every feature works on every Android phone (user decision, 2026-12-29).** Android 9 and newer, every
  brand, stock or custom ROM. Nothing is hard-coded for one phone, brand, screen size, camera set or computer (ports are
  excused): ask the phone what it is and what it can do, and decide by the answer. A brand's name only chooses words and
  the settings page to open. Where Android or a phone can't do something, use the next best way, or hide the button and
  say why in plain words. A feature is done when it was tried on simulated phones from Android 9 to the newest and on one
  real phone; say which versions and brands were not tried.
- **Privacy:** no telemetry, no runtime network calls except to the paired phone. Never log or persist
  notification text, OTPs, clipboard data, file contents, session keys or Keychain payloads. Wipe secret buffers.
- **Network binding:** Mac listeners (WebDAV, ADB bridge proxy) bind `127.0.0.1`. The phone binds
  `127.0.0.1:27777`, or `*:27777` only with Wireless Mode on and a pairing present, behind `LanAccessGuard` and
  v3 mutual auth. QR and code pairing turn Wireless Mode on; zero-click USB pairing only if the user never turned it off. The Mac's QR pairing listener binds one chosen LAN interface for at most 120 s. LAN peers must be
  RFC 1918 / link-local / ULA.
- **ADB isolation:** every device-level adb command uses `-s <serial>` for the paired phone only (USB, `model:`
  present, `pm path com.conduit.companion` succeeds, or `CONDUIT_PHONE_SERIAL` / `ANDROID_SERIAL`). Never plain
  `adb`, never "first device". Other ADB devices (Arduino, SBCs, other phones) are never addressed. One exception for a
  new phone (user decision 2026-12-27): installing the companion, only on the user's click that names the model, only
  when exactly one Android phone is on USB by the same entry rules and it has no companion. That click also covers, on the
  same phone (user decision 2026-12-28): reading its brand and two install switches, opening its Developer options, looking
  again for up to ten minutes, and showing its screen while it waits for its first PIN.
- **Shizuku:** adbd's TCP 5555 is shared with Shizuku (user decision 2026-12-12). Wireless scrcpy arms 5555, never
  moves adbd to another port, never closes it on disarm, and reaches it only through the encrypted bridge (never
  `adb connect <phone-ip>:5555`). The only direct network adb connection is the paired TLS Wireless debugging port,
  to arm or re-arm 5555 with no cable (serial-matched, verified, disconnected after). USB filters exclude `host:port`
  serials (including `:5555`), `127.0.0.1:` bridge serials and `._adb-tls-connect._tcp`.
- **scrcpy:** keep `SDL_MAC_BACKGROUND_APP` removed from scrcpy's environment (never `=1`).
- **Rust:** never `panic = "abort"`; no `unwrap`/`expect` in library code; tokio + thiserror; FFI types flat and
  `Send + Sync`.
- **Shell:** argument arrays only; validate package names and serials; no interpolation of untrusted strings.
- **Files:** remote paths jailed under `/sdcard`; never delete/rename `/`, `/sdcard`, `/storage`,
  `/storage/emulated/0`.
- **macOS UI:** no blocking I/O on the main actor; NSPanel toasts (never `UNUserNotificationCenter`); one
  window-level `NSVisualEffectView` at most.
- **Android:** honest permission reporting (Notification access, All Files Access, Restricted Settings on
  Android 15/16); `CompanionService` stays a `connectedDevice` foreground service.
- **Live tests:** never toggle phone Wi-Fi/data/tethering/Airplane Mode or reboot it while the Mac's internet runs
  through the phone (its hotspot, or a router the phone Ethernet-tethers).
- **Git:** no commit/push/branch operations without explicit user approval; this is a worktree of
  `~/Developer/conduit-v2` on branch `opt/audit-sweep`.

## Build and test gates

Run all four before reporting a code change as complete (counts verified 2026-12-29):

| Gate | Command | Expected |
|---|---|---|
| Rust | `cargo test --workspace` | 538 passed |
| Android | `. scripts/android-env.sh && (cd android && ./gradlew test)` | 695 debug unit tests (`testDebugUnitTest`) |
| Swift | `bash scripts/build-rust-ffi.sh --dev && swift test --package-path macos` | 1148 passed (1055 Swift Testing + 93 XCTest) |
| Xcode | `(cd macos && xcodegen generate) && xcodebuild -project macos/Conduit.xcodeproj -scheme Conduit -configuration Debug build CODE_SIGNING_ALLOWED=NO` | BUILD SUCCEEDED |

Run the app with `bash scripts/run-macos.sh [--release]` (signs the bundle so Local Network privacy allows LAN).
Install on the phone with `adb -s <serial> install -r <apk>`. Probe usage: `docs/HANDOFF.md` section 11.

## Where to start

`docs/HANDOFF.md` section 12 has the ordered next steps. The current top priority is the notification bugs on
the V2437 (stale rows; WhatsApp/Telegram/Instagram messages missing), section 7.1.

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
