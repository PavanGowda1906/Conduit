# Conduit for Windows

A Flutter app over the **same Rust core** as the Mac and Linux apps (`../crates`), talking to the same Android companion
(`com.conduit.companion`) over USB (`adb forward`) or encrypted Wi-Fi. Local-first, no accounts, no telemetry: nothing
talks to anything but your paired phone.

**Status: in development.** The UI is complete and runs on a built-in fake phone. The connection to a real phone is being
built (`docs/PORTING-STATUS.md`); there is no release yet.

## Layout

| Path | What |
|---|---|
| `lib/` | Flutter app. The UI talks only to `lib/bridge/conduit_api.dart`; `lib/src/rust/` is generated: do not edit. |
| `rust/` | `rust_lib_conduit_windows`: the flutter_rust_bridge layer (`rust/src/api/*`) over `conduit-ffi`. |
| `rust/host/` | `conduit_host`: Windows services (credentials, adb, clipboard, network, windows). No Flutter dependency. |
| `rust_builder/` | cargokit plugin that builds the Rust library during `flutter build`. |
| `windows/` | Win32 runner and the Inno Setup installer script. (`macos/` is the old port's development runner.) |
| `scripts/` | Toolchain check, build, scrcpy download, paired-phone serial. |
| `docs/` | Plan, status, contract, platform, UI and security documents. |

Build from a full checkout of the repository: `rust/Cargo.toml` depends on `../../crates/*`.

## Set up a clean PC (Windows 11 x64)

```powershell
winget install Git.Git
winget install Rustlang.Rustup
winget install Microsoft.VisualStudio.2022.BuildTools --override "--quiet --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
git clone -b stable https://github.com/flutter/flutter.git C:\dev\flutter
git -C C:\dev\flutter checkout -B stable 3.50.1      # the version CI pins
```

1. Add `C:\dev\flutter\bin` to your user `PATH`, open a new terminal and run `flutter --version` once.
2. Turn on **Developer Mode** (Settings > System > For developers): Flutter plugins need symlinks.
3. For a phone: Android platform-tools (`adb`), from Android Studio or on `PATH`.
4. Only for the installer: `winget install JRSoftware.InnoSetup`.
5. Check it, from the repository root (reads only, no network):

```powershell
powershell -ExecutionPolicy Bypass -File windows\scripts\check-toolchain.ps1
```

Keep the checkout out of folders that sync (OneDrive): a sync client can lock or upload build output.

## Run

```powershell
cd windows
flutter pub get
flutter run -d windows --dart-define=CONDUIT_FAKE=demo    # the UI with a fake phone
flutter run -d windows                                    # the app on the Rust core
flutter run -d windows -t lib/legacy_main.dart             # the older app, for comparison
```

`flutter pub get` may rewrite `windows/flutter/generated_plugin_*` and `macos/Flutter/GeneratedPluginRegistrant.swift` with
other line endings only. Restore them with `git checkout -- <file>` unless a plugin really changed.

## Test

`scripts\test-windows.ps1` runs all of these and sums them up. By hand, from the repository root:

```powershell
cargo test --workspace                                                    # the shared core
cargo test --manifest-path windows/rust/Cargo.toml --workspace            # bridge + conduit_host
cargo check --manifest-path windows/rust/host/Cargo.toml --target x86_64-pc-windows-msvc
powershell -ExecutionPolicy Bypass -File windows\scripts\phone-serial.ps1 -SelfTest
cd windows; flutter analyze; flutter test                                 # the UI, no Rust and no phone needed
```

The clipboard test uses a private clipboard, and the Credential Manager test makes one entry with made-up values and
removes it. One test needs a real adb and is ignored by default. It starts an adb server of its own that sees no devices:

```powershell
$env:ANDROID_ADB_SERVER_PORT=5099; $env:ADB_USB=0; $env:ADB_MDNS=0
cargo test --manifest-path windows/rust/host/Cargo.toml --lib live_first_call -- --ignored --nocapture
```

Close that window afterwards, so nothing else uses these settings.

Without `--workspace`, the second command tests the bridge crate only and skips `conduit_host`.

## From the command line

`conduit-cli.exe` lies next to the app. It keeps no connection: each command connects, does its work and ends. The phone
takes one connection, so while Conduit runs (also in the tray) the commands that need it say so; `send` hands the files to
the app, which asks in its window.

| Command | What |
|---|---|
| `status [--json]` | connects and says how |
| `devices [--json]` | phones on the cable, and whether Conduit is on them |
| `pair` | pairs by the phone's link, pasted when asked; nothing is saved before you compared the codes |
| `send <file>... [--to <folder>]` | copies files to the phone (`Download/Conduit`); replaces nothing |
| `ls [<folder>] [--json]` | lists a folder of the phone |
| `get <file> [<file or folder here>] [--force]` | copies a file from the phone |
| `rm <path> [--recursive] [--yes]` | deletes on the phone, after a question |
| `clip get`, `clip set` | prints the phone's clipboard; puts text from the input there |
| `mirror [--record]` | the phone's screen over the cable; recordings go to `Videos\Conduit` |
| `doctor [--json]`, `diagnostics` | checks this PC; the text names no phone, address or folder |
| `cleanup [--data]` | what the uninstaller runs: removes Conduit from sign-in, Send to and the taskbar; `--data` also pairings and settings |

Exit codes: 0 done, 1 failed, 2 wrong use, 3 no phone or not paired, 4 adb missing, 5 not allowed, 6 timeout.

## Build the zip and the installer

```powershell
cd windows
powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1 -Zip [-Installer]
```

It runs the tests, downloads scrcpy, builds the release app and writes `build\dist\Conduit-Windows-<version>-x64.zip`
(portable), `Conduit-Setup-<version>.exe` (per user, no admin rights, needs Inno Setup 6) and `SHA256SUMS.txt`. Both are
**unsigned** for now: SmartScreen warns on first run. On GitHub the same build is started by hand ("Windows release build");
it publishes nothing. What Conduit leaves on a PC and how it goes away: `docs/PLATFORM.md`.

### The phone app (optional)

A build can bring the Android app along: `companion.apk` and `companion.json` in a folder `companion` next to the program.
Without them Conduit simply has none to offer. Build the APK in `android/` (JDK 17 and the Android SDK) with
`gradlew :app:assembleOptimized`, copy `app/build/outputs/apk/optimized/app-optimized.apk`, and write:

```json
{"version": "<versionName>", "sha256": "<Get-FileHash companion.apk>"}
```

Conduit refuses the APK when the hash differs. Never commit the APK.

### scrcpy (Mirror and Camera)

Mirror and Camera run the official scrcpy client as a child process (argument arrays only, always for the paired phone).
`scripts\fetch-scrcpy-windows.ps1` downloads v5.0.1 from its GitHub release, checks its SHA-256 against the hash pinned
in the script and unpacks it to `windows\scrcpy\` (git-ignored); the build copies it next to the app.

The Mac app builds scrcpy with patches that the official Windows build does not have:

| Mac patch | On Windows |
|---|---|
| Rotate a running camera window | The camera window closes and opens again for about a second when the phone turns. |
| Camera and microphone clocks | On some phones a camera recording with the phone's microphone can get a broken timeline. Muted recordings are fine. |
| Longer listen backlog | If a launch says "Server connection failed", start it again. |

Recordings end by asking scrcpy's window to close, so the MP4 gets its index.

## Generated bindings

`lib/src/rust/` and `rust/src/frb_generated.rs` are committed, so building needs no code generator. Only after changing
`rust/src/api/`:

```powershell
cargo install flutter_rust_bridge_codegen --version 2.13.0    # must match rust/Cargo.toml and pubspec.yaml
cd windows; flutter_rust_bridge_codegen generate
```

## Live checks with a phone

Scripts and checks address the paired phone only:

```powershell
$env:CONDUIT_PHONE_SERIAL = powershell -ExecutionPolicy Bypass -File windows\scripts\phone-serial.ps1
```

It prints the serial of the one USB phone that has the companion, or fails; with several phones, set
`CONDUIT_PHONE_SERIAL` yourself. Never run plain `adb <command>`.

## Documents

| Document | Contents |
|---|---|
| [`docs/PORTING-STATUS.md`](docs/PORTING-STATUS.md) | what works, gaps against the core, baseline |
| [`docs/PLATFORM.md`](docs/PLATFORM.md) | platform architecture, modules, commands |
| [`docs/UI.md`](docs/UI.md) | the Flutter UI and its demo |
| [`docs/BRIDGE-CONTRACT.md`](docs/BRIDGE-CONTRACT.md) | the interface between UI and platform, with changelog |
| [`docs/SECURITY-WINDOWS.md`](docs/SECURITY-WINDOWS.md) | Windows-specific security rules |
| [`docs/WINDOWS-LIVE-CHECK.md`](docs/WINDOWS-LIVE-CHECK.md) | what to try by hand on a real PC and phone |
| [`docs/WINDOWS-PORT-PLAN.md`](docs/WINDOWS-PORT-PLAN.md) | the plan |
