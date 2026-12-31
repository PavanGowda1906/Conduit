# Windows platform (Track A)

How the Windows side below the UI is built. Status per feature: `PORTING-STATUS.md`. Rules: `../CLAUDE.md`,
`SECURITY-WINDOWS.md`.

## Layers

```
Flutter UI (lib/)  ->  ConduitApi (lib/bridge/conduit_api.dart)
                         RustConduitApi (A3)          FakeConduitApi (tests, demo)
                           flutter_rust_bridge, lib/src/rust/** (generated)
                         rust_lib_conduit_windows (rust/src/api/*, singleton in rust/src/core.rs)
                           conduit-ffi (../crates)    conduit_host (rust/host)
```

`conduit-ffi` is the same core as on the Mac: tunnel, pairing, RPCs, files. `conduit_host` is everything that needs Windows.
It has no Flutter dependency, so its tests run without a Flutter build.

## `conduit_host` modules (today, inherited)

| Module | What | Next step |
|---|---|---|
| `adb` | find adb, paired-phone serial rules, the few adb calls the app makes | A1: bundled copy first, pinned serial only |
| `clipboard` | read and write the PC clipboard | A1: all three exclusion formats, clear if ours |
| `creds` | the pairing in Credential Manager (`CNDW` v1) | A1: machine-local, several phones |
| `settings` | prefs JSON | A1: `%LOCALAPPDATA%\Conduit`, schema version |
| `discovery` | mDNS `_conduit._tcp`, ordering of addresses | A2 |
| `gateway`, `lan` | Wi-Fi gateways, interfaces for QR pairing | A2 |
| `hotkeys`, `window`, `winmgmt` | global hotkeys, window styles, other programs' windows, monitors | A4, A6 |
| `host` | this PC's display name, sent to the phone when pairing | |

To come: `proc` (Job Object), logs (A1), BLE and cable binding (A2), tray, single instance, overlay host, power and focus
(A4), `scrcpy` (A5), `pcmode` (A6), `remote_pc` (A7), CLI and diagnostics (A8).

## Commands

| Command (repository root) | What |
|---|---|
| `windows\scripts\check-toolchain.ps1 [-Json]` | PASS / WARN / FAIL per build tool; no network; exit 1 on a FAIL |
| `windows\scripts\phone-serial.ps1 [-SelfTest]` | the paired phone's USB serial; exit 0 one, 1 none, 2 several, 3 no adb |
| `windows\scripts\fetch-scrcpy-windows.ps1` | the pinned scrcpy release |
| `windows\scripts\build-windows.ps1 [-Zip] [-Installer] [-SkipTests]` | tests, release build, zip, installer |

Run them with `powershell -ExecutionPolicy Bypass -File <script>`. Gates: `../README.md`, Test.

## Known limits

- `cargo test --manifest-path windows/rust/Cargo.toml` alone tests the bridge crate only; add `--workspace` for
  `conduit_host`. While the bridge does not compile, use `--manifest-path windows/rust/host/Cargo.toml`.
