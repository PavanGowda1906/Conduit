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
| `clipboard`, `dib` | the PC clipboard: every write private, one-time codes for 45 s, clear if ours; the bitmap layout | |
| `creds` | the pairings in Credential Manager (`CNDW` v1), on this PC only, one entry per phone | |
| `hold` | a finished pairing waits here, in memory, for "Codes match" | |
| `usb_bus` | the serial numbers on this PC's USB ports, asked from Windows: proof of the cable when adb writes no `usb:` | |
| `usb_pair` | the phone's side of USB pairing, asked through adb; both sides hold | try it with a phone, then turn it on (`PORTING-STATUS.md`, A3) |
| `prefs` | `%LOCALAPPDATA%\Conduit\settings.json`; the app's settings are under `app` | |
| `proc` | children without a window that end with the app; stopping one gently | |
| `diag` | rotating log in `%LOCALAPPDATA%\Conduit\logs`; takes names from the code and numbers only | |
| `crash` | keeps memory out of crash reports; called when the Rust library loads | |
| `names` | safe names for files from the phone, same rules as `windows_safety.dart` | A9 |
| `received` | files that arrive from the phone: written beside their place, marked as coming from elsewhere, then named; `Downloads\Conduit`; names for recordings in `Videos\Conduit` | screenshots |
| `open` | opens an http or https link in the browser, nothing else | SECURITY 1.4: files and Explorer |
| `companion` | the bundled phone app, SHA-256 checked | A8: bundle it |
| `adapters` | the PC's network adapters, which are real, and which cable may be used | |
| `discovery` | recognises the paired phones' mDNS adverts; the one list of addresses to dial | |
| `upstream` | finds the phone when it is the internet source of this PC's router | |
| `ble` | asks the phone for its addresses over Bluetooth LE | |
| `gateway`, `lan` | Wi-Fi gateways, interfaces for QR pairing | |
| `shell` | everything around the window (next section) | |
| `scrcpy` | the bundled scrcpy: its files, arguments, environment, why it ended | |
| `wireless` | adb without the cable: every command it may send | |
| `pcmode` | PC Mode's display size, the apps on it, the phone settings it needs, levels | |
| `remote_pc` | the phone's input on this PC, pictures of a monitor | |
| `winmgmt` | other programs' windows, monitors | |
| `doctor` | the checks for diagnostics and `conduit-cli doctor` | |
| `hello` | Windows Hello: is it set up, ask | |
| `instance` | whether the app runs (its mutex) | |
| `hotkeys`, `window` | the older app's hotkeys and window styles | remove with it |
| `host` | this PC's display name, sent to the phone when pairing | |

## The shell (`conduit_host::shell`)

One thread, `conduit-shell`, owns a hidden top-level window (class `ConduitShell`) and everything that hangs on it. Other
threads only post jobs to it (`WM_APP`) and wait at most 3 s. What happens comes back as a `Signal`; in Dart that is
`rust_api_shell.dart`. Rust answers calls on several threads, so Dart sends them one after the other.

| File | What |
|---|---|
| `win.rs` | the thread, tray icon (added again when Explorer restarts), hotkeys, power, keep-awake, Focus (every 2 s) |
| `overlay.rs`, `layout.rs` | the pop-ups: never take the focus, not in Alt+Tab or the taskbar, left out of screenshots; newest next to the corner, four at most; the time stops while the pointer is on one; system colours with high contrast |
| `chord.rs` | "Ctrl+Alt+M" to key codes. Without Ctrl, Alt or Win only F and media keys |
| `launch.rs` | what a second start may ask for |
| `startup.rs` | "Start with Windows" (`HKCU\…\Run`, value `Conduit`); off in Task Manager counts as off |
| `explorer.rs` | "Send to", the jump list, the badge on the taskbar button |
| `media.rs` | WinRT: media controls, "Do not disturb", the generic toast. Called from Rust directly, no C++ helper |

Messages: `WM_APP` jobs, `+1` tray, `+2` pop-ups; `WM_COPYDATA` with tag `0x434E4454` is a second start.

The runner owns the main window: one per user, its place (`HKCU\Software\Conduit\Windows`), the app id `Conduit.Windows`.
`lib/startup.dart` decides when it shows and what closing does: hide, if "Close to tray" is on and the icon is there, else
clean up and quit. File dialogs stay with the `file_selector` plugin.

Limits: letters in hotkeys are key positions of the current layout. Hotkeys do not reach Conduit while a program that runs as
administrator refuses them, and nothing shows on the sign-in or UAC screen. The screen may still sleep while the PC is kept awake.

## Mirror, camera and app windows

`conduit_host::scrcpy` builds the arguments (always `--serial=<paired phone>`), starts scrcpy without a console and in the
job that ends with Conduit, and reads its output for a few words only. `SDL_MAC_BACKGROUND_APP`, `ADB_SERVER_SOCKET` and
`ANDROID_SERIAL` never reach it. `rust/src/mirrors.rs` knows the open windows by id. Stopping closes the window and waits (3 s,
15 s with a recording) before it ends the process, by its pid. Quitting Conduit waits the same way.

| scrcpy ended because | Failure code |
|---|---|
| its window was closed | none |
| the phone is gone | `phoneOffline` |
| the phone did not allow this PC | `permissionDenied` |
| another app uses the camera | `conflict` |
| the phone's Android is too old for it | `unsupported` |

Through the tunnel the picture is at most 1600 pixels and 6 Mbit/s unless the user chose otherwise.

## adb without the cable

`conduit_host::wireless` holds every command as a `Step`; what is not allowed cannot be built: another port than 5555,
`adb usb`, `adb connect` to the phone's 5555.

1. With the cable: `tcpip 5555` unless adbd listens there already; the phone is told the port.
2. Over the network: the tunnel's local end (`127.0.0.1`, a free port chosen by Windows), `adb connect` to it, then
   `ro.serialno` and the companion are checked. Only then does anything use it.
3. Port closed and no cable: the phone's own paired Wireless debugging, found with `adb mdns services` at the tunnel's
   address, checked the same way, used for `tcpip 5555` and disconnected.

The ADB bridge switch and wireless mirroring are one thing. Turning it off stops the forwarding on the phone.

## PC Mode

`rust/src/api/pc_mode.rs` runs a session: settings on the phone, scrcpy with `--new-display`, Conduit's desktop on it
(`DesktopActivity` of the companion), then the list of its windows every 1.5 s. At the end the desktop is closed and the settings
go back. `%LOCALAPPDATA%\Conduit\pc-mode-settings.txt` holds the phone's own values (serial, setting, number) meanwhile.
The display is the monitor's work area without title bar and borders, one pixel for one, at most 3840x2160, at three quarters of
the monitor's density. Monitors count from the main one, then left to right.

## Remote PC

`rust/src/remote_pc.rs` decides, `conduit_host::remote_pc` acts. Input goes through `SendInput`; pictures are JPEG, as the
phone expects, at the size and rate it asks for (15 a second at most). An unchanged screen is not sent again. One picture of
1600 pixels took 30 ms and 117 KB here (release build, one try), so there is no GPU path. Everything held down is let go when
a session ends or input was lost.

Limits: no input reaches windows that run as administrator, and neither input nor pictures the UAC or sign-in screen. Keys are
positions of the keyboard; text arrives as written.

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

## What Conduit leaves on a PC

| Where | What | Removed by |
|---|---|---|
| `%LOCALAPPDATA%\Conduit` | settings, logs, app icons, PC Mode's phone settings | `conduit-cli cleanup --data` |
| Credential Manager, `com.conduit.windows.session…` | pairings | the same, or "Forget" in Conduit |
| `HKCU\…\CurrentVersion\Run`, value `Conduit` | "Start with Windows" | its switch, `cleanup` |
| `%APPDATA%\Microsoft\Windows\SendTo\Conduit.lnk` | Send to | its switch, `cleanup` |
| the jump list of `Conduit.Windows` | its tasks | its switch, `cleanup` |
| `HKCU\Software\Conduit\Windows` | the window's place | the uninstaller |
| `HKCU\Software\Classes\AppUserModelId\Conduit.Windows` | the name on the generic notification | the uninstaller |
| `Downloads\Conduit`, `Videos\Conduit` | the user's files | never |

The uninstaller runs `cleanup`. Without the installer (zip), run it before deleting the folder.

## Signing

`windows-release.yml` signs when the repository secrets `WINDOWS_CERTIFICATE_BASE64` and `WINDOWS_CERTIFICATE_PASSWORD` exist.
Locally: `-Certificate`, with the password in `CONDUIT_SIGN_PASSWORD`.

## Commands

| Command (repository root) | What |
|---|---|
| `windows\scripts\check-toolchain.ps1 [-Json]` | PASS / WARN / FAIL per build tool; no network; exit 1 on a FAIL |
| `windows\scripts\phone-serial.ps1 [-SelfTest]` | the paired phone's USB serial; exit 0 one, 1 none, 2 several, 3 no adb |
| `windows\scripts\fetch-scrcpy-windows.ps1` | the pinned scrcpy release |
| `windows\scripts\build-windows.ps1 [-Version x.y.z] [-Zip] [-Installer] [-Certificate x.pfx] [-SkipTests]` | tests, release build, `conduit-cli`, licenses, zip, installer, `SHA256SUMS.txt` |
| `windows\scripts\test-windows.ps1 [-Core]` | every check, with a summary |
| `windows\scripts\run-windows.ps1 [-Fake] [-Release]` | build and start |
| `windows\scripts\rust-licenses.ps1` | license texts of the Rust libraries |

An adb server that Conduit had to start closes with Conduit; one that was already running stays.

Run them with `powershell -ExecutionPolicy Bypass -File <script>`. Gates: `../README.md`, Test.

## Known limits

- `cargo test --manifest-path windows/rust/Cargo.toml` alone tests the bridge crate only; add `--workspace` for
  `conduit_host`. While the bridge does not compile, use `--manifest-path windows/rust/host/Cargo.toml`.
