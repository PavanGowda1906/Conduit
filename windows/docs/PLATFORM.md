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

## `conduit_host` modules

| Module | What | Next step |
|---|---|---|
| `adb` | find adb, paired-phone serial rules, the few adb calls the app makes | |
| `clipboard`, `dib` | the PC clipboard: every write private, one-time codes for 45 s, clear if ours; the bitmap layout | A4: call `clear_if_ours` on quit |
| `creds` | the pairings in Credential Manager (`CNDW` v1), on this PC only, one entry per phone | |
| `hold` | a finished pairing waits here, in memory, for "Codes match" | |
| `usb_pair` | the phone's side of USB pairing, asked through adb; both sides hold | try it with a phone, then turn it on (`PORTING-STATUS.md`, A3) |
| `prefs` | `%LOCALAPPDATA%\Conduit\settings.json`; the app's settings are under `app` | |
| `proc` | children without a window that end with the app; stopping one gently | A5: scrcpy joins through `attach_pid` |
| `diag` | rotating log in `%LOCALAPPDATA%\Conduit\logs`; takes names from the code and numbers only | |
| `crash` | keeps memory out of crash reports | A4: call it first thing at start |
| `names` | safe names for files from the phone, same rules as `windows_safety.dart` | A9 |
| `companion` | the bundled phone app, SHA-256 checked | A8: bundle it |
| `adapters` | the PC's network adapters, which are real, and which cable may be used | |
| `discovery` | recognises the paired phones' mDNS adverts; the one list of addresses to dial | A3: names for the sources |
| `upstream` | finds the phone when it is the internet source of this PC's router | A3: run it while disconnected |
| `ble` | asks the phone for its addresses over Bluetooth LE | A3: `BleStatus` |
| `gateway`, `lan` | Wi-Fi gateways, interfaces for QR pairing | |
| `hotkeys`, `window`, `winmgmt` | global hotkeys, window styles, other programs' windows, monitors | A4, A6 |
| `host` | this PC's display name, sent to the phone when pairing | |

To come: tray, single instance, overlay host, power and focus
(A4), `scrcpy` (A5), `pcmode` (A6), `remote_pc` (A7), CLI and diagnostics (A8).

## Finding the phone

The addresses are dialled in this order, each once. An address only says where to try: the paired handshake decides
whether it is the phone.

| Source | How | Kept when |
|---|---|---|
| mDNS | the phone advertises `_conduit._tcp` with a tag that changes every 15 minutes; `conduit-protocol` recognises it for every paired phone (older phone apps send a plain id) | on one of the PC's own networks |
| Reported | the phone says so itself while connected (`sys.lan`) | same |
| Last address | saved with the pairing | same, and no other paired phone was seen there |
| Gateway | the PC is on the phone's hotspot | same |
| Bluetooth | the phone answers a fresh challenge, sealed with the pairing key | private IPv4 |
| Behind the router | ICMP echoes with TTL 2 to 4 toward 192.0.2.1 (documentation only), 8 fixed bytes each | private IPv4 before the first public hop; not when it may be another paired phone |

- **mDNS and the firewall.** The PC only listens, on all networks (`mdns-sd` opens UDP 5353), and never advertises.
  Windows Firewall may ask the first time. After "Cancel" adverts may not arrive; the other sources still work.
- **Router probes** need no administrator rights. None is sent while Windows sends its traffic through a VPN or a
  virtual adapter. They can reach the provider's first routers.
- **Network cable.** Only real Ethernet hardware counts, by what the driver says, not by name: Hyper-V, WSL, VPN,
  Bluetooth and mobile broadband adapters are never offered. A cable is chosen by itself when Windows prefers it, when
  there is no Wi-Fi, or when it leads to the same router as the Wi-Fi. A Hyper-V *external* switch takes over the real
  cable's address, so that cable is not offered.
- **Bluetooth** needs an adapter with Bluetooth LE that is switched on. Conduit does not switch it on and does not pair
  the phone in Windows' settings. It listens 10 s at a time with pauses of 5 to 60 s, and asks a phone that is near but
  not reachable less and less often, up to every 10 minutes.

**Not tried yet:** anything with a phone (mDNS, Bluetooth, behind a router), a real network cable, a router that answers
the probes, and what Windows Firewall does after "Cancel".

The checks that look at the PC itself are ignored by default and print counts only, never names or addresses:

```powershell
cargo test --manifest-path windows/rust/host/Cargo.toml --lib live_ -- --ignored --nocapture --skip live_first_call
```

## Commands

| Command (repository root) | What |
|---|---|
| `windows\scripts\check-toolchain.ps1 [-Json]` | PASS / WARN / FAIL per build tool; no network; exit 1 on a FAIL |
| `windows\scripts\phone-serial.ps1 [-SelfTest]` | the paired phone's USB serial; exit 0 one, 1 none, 2 several, 3 no adb |
| `windows\scripts\fetch-scrcpy-windows.ps1` | the pinned scrcpy release |
| `windows\scripts\build-windows.ps1 [-Zip] [-Installer] [-SkipTests]` | tests, release build, zip, installer |

An adb server that Conduit had to start closes with Conduit; one that was already running stays.

Run them with `powershell -ExecutionPolicy Bypass -File <script>`. Gates: `../README.md`, Test.

## Known limits

- `cargo test --manifest-path windows/rust/Cargo.toml` alone tests the bridge crate only; add `--workspace` for
  `conduit_host`. While the bridge does not compile, use `--manifest-path windows/rust/host/Cargo.toml`.
