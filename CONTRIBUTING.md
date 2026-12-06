# Contributing to Conduit

Thanks for helping. Conduit is a local-first continuity suite: a macOS app, a Windows app and an
Android companion that only ever talk to the user's own paired phone. Contributions of every size are
welcome: bug reports, fixes, tests, docs and features.

By taking part you agree to follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## Ground rules

These rules are not negotiable; a pull request that breaks one is not merged.

1. **Privacy first.** No telemetry, analytics, crash reporters or network calls to anything but the
   paired phone. Never log, print or write to disk notification text, OTPs, clipboard contents, file
   contents, session keys or credential payloads. Zero secret buffers after use. Tests and probes may
   record lengths, counts and keys, never content.
2. **Paired-phone-only ADB.** Every device command passes `-s <serial>`, chosen only from USB entries
   in `adb devices -l` that belong to the paired phone. Never run plain `adb <command>`, never pick
   "the first device", never touch TCP port `5555`.
3. **No shell interpolation.** Run processes with argument arrays. Validate package names, serials and
   paths before they reach a command. Remote file paths stay jailed under `/sdcard`.
4. **No personal data in the repo.** Don't commit device serials, IP addresses, Wi-Fi names, pairing
   ids, screenshots of real notifications or probe output from your own devices. Tests use
   placeholders such as `TESTSERIAL00001` and documentation-range addresses. Probe results stay in the
   git-ignored `scripts/probes/results/`.
5. **Small dependencies.** Ask in an issue before adding a dependency. No HTTP client crates in Rust;
   Android stays on AndroidX + Compose.
6. **Rust.** No `.unwrap()` / `.expect()` outside tests, never `panic = "abort"`, `thiserror` for
   errors, `tokio` for async.

The full engineering rules, architecture and known issues are in [`CLAUDE.md`](CLAUDE.md) and
[`docs/HANDOFF.md`](docs/HANDOFF.md); the Windows app adds its own in
[`windows/CLAUDE.md`](windows/CLAUDE.md).

## Repository layout

| Path | What |
|---|---|
| `crates/` | Shared Rust core: protocol, transport, VFS, WebDAV, FFI |
| `macos/` | Swift / SwiftUI macOS app |
| `windows/` | Flutter + Rust (flutter_rust_bridge) Windows app, built on the same crates |
| `android/` | Kotlin / Compose Android companion |
| `scripts/` | Build, test and read-only probe scripts |

## Getting set up

See the [README](README.md) for toolchains. In short: Rust stable, Xcode + `xcodegen` for macOS,
JDK 17 + Android SDK 35 for Android, Flutter 3.50 + Visual Studio 2022 (C++ workload) for Windows.

## Before you open a pull request

Run the gates for every part you touched; CI runs all of them on every pull request.

```sh
# Shared Rust crates (always, if crates/ changed)
cargo test --workspace --locked
cargo test -p conduit-ffi --example rtt_probe --locked

# macOS app
bash scripts/build-rust-ffi.sh --dev
swift test --package-path macos
(cd macos && xcodegen generate)
xcodebuild -project macos/Conduit.xcodeproj -scheme Conduit -configuration Debug build CODE_SIGNING_ALLOWED=NO

# Android companion
(cd android && ./gradlew :app:testDebugUnitTest :app:assembleDebug)

# Windows app (from windows/)
(cd rust && cargo test --workspace --locked)
flutter analyze
flutter test test
# On Windows, the full release build: scripts\build-windows.ps1 -Zip
```

If you change `windows/rust/src/api/*`, regenerate the bridge with
`flutter_rust_bridge_codegen generate` (from `windows/`) and commit the generated files.

Behaviour that depends on the phone's OEM build (OriginOS, One UI and so on) must be checked on a
real device. Say in the pull request which phone and Android version you tested on, without serials
or addresses.

## Pull requests

- Branch from `main` and keep each pull request to one change. No drive-by refactors.
- Write commit messages in the imperative ("Fix stale alerts after disconnect") and explain *why* in
  the body when it isn't obvious.
- Add or update tests with the change. Bug fixes come with a test that failed before the fix.
- Update the docs a change affects (README, `docs/HANDOFF.md`, `windows/docs/PORTING-STATUS.md`).
- UI changes: include before / after screenshots with no real notifications, messages or files visible.
- Keep the macOS and Windows apps in step: a feature or fix on one should note what the other needs.

## Reporting bugs

Open an issue with the platform and version (macOS / Windows build, Android version and phone model),
what you did, what you expected and what happened. Redact anything personal from logs and screenshots.

Security problems: please don't open a public issue. Use **Report a vulnerability** on the repository's
Security tab instead.

## License

Conduit is licensed under the [GNU General Public License v3.0 or later](LICENSE). By contributing you
agree that your contributions are licensed under the same terms.
