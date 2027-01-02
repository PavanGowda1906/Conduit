# Windows port status

The living status page of the Windows port. Platform rows belong to Track A (Manoj), the last section to Track B
(Yashas). Plan and feature IDs: `WINDOWS-PORT-PLAN.md` §7. Security items: `SECURITY-WINDOWS.md`.

## Baseline and legend

- Base: `windows` = Pavan's `opt/audit-sweep` (4314d83) + `windows/` imported from the old port (4399823) + Track B's UI.
- The old port was written against an older `conduit-ffi` and only ever run on a Mac. Nothing in it counts as verified
  on Windows.
- Status: `todo` → `in progress` → `fake-ready` (UI on `FakeConduitApi`) → `rust-ready` (backend and contract built and
  unit-tested) → `live-verified` (real Windows PC and real phone, in `WINDOWS-LIVE-CHECK.md`) → `done`.
- Old bridge column: **wrapped** = `windows/rust/src/api` calls it, **partial** = some of it, **missing** = nothing. All
  of it has to compile again first (see the baseline audit).

## Track A status

| Feature | Platform part | Status | Prompt |
|---|---|---|---|
| W-P0-03 | Root and Windows docs, ignore rules | done | A0 |
| W-P0-04 | Audit, Windows CI | in progress: the `windows-rust` bridge step and the `windows` job should turn green with A3 (not run on CI yet) | A0, A3 |
| W-P0-05 | `check-toolchain.ps1`, `phone-serial.ps1`, clean-machine steps | done | A0 |
| W-P1-02/03/10 | Credentials, clipboard, prefs, adb, processes, logs | done in `conduit_host`; the app uses it from A3 | A1 |
| W-P2-03/04 | mDNS, adapters, gateway, router probes, cable choice, BLE | in `conduit_host`, not in the app yet; not tried with a phone or a cable | A2, A3 |
| W-P1-01..06, 11, 12, W-P2-01/02/05/06 | Bridge v1 and `RustConduitApi` | in progress: connection, phones, pairing and settings are on the real platform (section A3) | A3 |
| W-P1-09 | Tray, hotkeys, single instance, overlay host | todo | A4 |
| W-P1-07/08, W-P2-09 | Mirror, camera, ADB bridge, wireless scrcpy | todo | A5 |
| W-P2-07/08/11 | PC Mode, app windows, levels | todo | A6 |
| W-P2-10 | Remote PC | todo | A7 |
| W-P2-13 | Diagnostics, packaging, CLI | todo | A8 |
| W-P3 | Windows-only features | todo | A9 |

## Capability gap: `conduit-ffi` against the old bridge and the contract

Audited 2026-12-31 against `upstream/opt/audit-sweep` (4314d83; `crates/` here is identical). Files are in
`crates/conduit-ffi/src/`. **†** = new in the 20 commits `opt/audit-sweep` has beyond `main`.

| Capability | Core source | Old bridge | Contract | Plan item |
|---|---|---|---|---|
| Client, connect, disconnect, ping, shutdown | `lib.rs` | wrapped | D1, D2 | W-P1-01 |
| Session snapshot, epoch, peer, problem (`subscribe_session`, `session`) | `lib.rs` | wrapped (`watch_session`) | D2 | W-P1-01 |
| Probe now, route hold | `lib.rs` | wrapped | D2 | W-P1-01 |
| USB presence, cable owner and policy (`watch_usb_cable`, `set_usb_phone_policy`) | `lib.rs`, `phones.rs` | missing | D2 `usbPresence` | W-P2-02 |
| Transport mode, LAN endpoints, `sys.lan`, permissions | `lib.rs` | wrapped | D2 (permissions: no member) | W-P1-01, W-P2-03 |
| Cable binding (`set_cable_interface`, `redial_when_idle`, `lan_local_address`) | `lib.rs` | wrapped | D2 | W-P2-03 |
| Several phones (`for_paired_phone`, `for_phone`) | `phones.rs`, `lib.rs` | wrapped: saved phones, switch, rename, forget | D3 roster | W-P2-01 |
| Pairing from a copied `conduit://pair` link, QR listener | `pairing.rs` | wrapped, held until "Codes match" | D3 | W-P1-02 |
| QR pairing when the phone cannot reach the PC (`dial_phone`) | `pairing.rs` | missing | D3, inside QR pairing | W-P2-04 |
| Zero-click USB pairing (`pair_over_usb`, `UsbPhoneWatcher`) | `usb_pair.rs` | own version: both sides hold (`conduit_host::usb_pair`); **switched off** | D3 | W-P2-02 |
| New phone on USB without the companion (`NewUsbPhone`, `subscribe_new_phone`) † | `usb_pair.rs`, `lib.rs` | missing | none | W-P2-05, W-P3-13 |
| BLE finder and rotating tags (`BleLink`) | `ble.rs` | missing | D3 | W-P2-04 |
| Notifications: list, live/stale events, quiet rows, hide sensitive, dismiss | `lib.rs` | partial: no list call, no silent or call flags | D4 | W-P1-04 |
| Notification reply and action buttons | `lib.rs` | wrapped | none | W-P1-04 |
| Open a notification on the phone, its picture † | `lib.rs` | missing | none | W-P1-04 |
| Who is calling (`caller_name`, `is_call`) † | `lib.rs` | missing | partly: `AlertItem.kind`; `CallState` has no name | W-P1-04 |
| Call state, answer, end | `device.rs` | wrapped | D4 | W-P1-04 |
| Running call: mute, hold, keypad, route (`call_command`, `CallControlsInfo`) † | `device.rs` | missing | none | W-P1-04 |
| Call recording and talking through the PC † | not in `conduit-ffi`: done by the Mac and Linux apps | missing | none | not planned |
| Clipboard text and image, auto-sync, push events | `device.rs` | wrapped | D6 | W-P1-03 |
| Telemetry: battery, media, call | `device.rs` | wrapped | D7 (`network`, `signal`, `wifiSsidKnown` have no source: null) | W-P1-11 |
| Player: position, seek, speed, rating, own buttons (`player_command`, `player_icon`) | `device.rs` | missing: basic media keys only | D7 play, pause, next, previous, seek | W-P1-11 |
| Ring the phone; phone theme and `set_mac_theme` | `device.rs` | wrapped | none | W-P1-11, W-P2-12 |
| Files: list, stat, mkdir, rename, delete, storage, download, upload | `files.rs` | wrapped | D8 | W-P1-05 |
| File search (`vfs_search`), live progress (`vfs_active_transfers`) | `files.rs` | missing | D8 | W-P1-05 |
| Transfers that wait for the phone and go on (`vfs_transfer_waits`, `_settled`), quiet downloads † | `files.rs` | missing | D8 `paused`; no resume member | W-P1-05 |
| Thumbnails, media queries | `files.rs` | wrapped | none (`VfsEntry.hasThumbnail` only) | W-P1-05 |
| WebDAV mount server | `files.rs` | missing | none (Cloud Files instead) | W-P3-03 |
| App list | `apps_camera.rs` | wrapped | D9 (`isRunning` has no source: null) | W-P1-06 |
| App icons | `apps_camera.rs` | wrapped | none (`AppEntry.hasIcon` only) | W-P1-06 |
| App details, launch, stop, uninstall, install | not in `conduit-ffi`: adb in `conduit_host` | partial: no stop, no details | D9 | W-P1-06 |
| Screenshot handoff, shares, open link or file on the phone | `handoff.rs`, `share.rs` | wrapped | D10 | W-P1-12 |
| Surface requests from the phone and what can start here (`subscribe_phone_surfaces`), lens requests † | `surfaces.rs` | missing | none (D13 is about video surfaces) | W-P2-06 |
| Wireless mirror and camera (H.264), keyframes | `media.rs` | missing | D11 native engine, D13 frames: need a decoder (A7) | W-P2-06, W-P3-05 |
| Live touch, scroll, key, text, edit; media clock | `media.rs` | missing | D13 | W-P2-06 |
| Camera sensors, orientation watch | `apps_camera.rs` | wrapped | D11 `cameraOptions`; rotation inside the host | W-P1-07 |
| Phone torch | `apps_camera.rs` | missing | none | W-P1-07 |
| ADB bridge: state, enable, arm, proxy | `adb_bridge.rs` | wrapped, but refuses 5555 (SECURITY 7.2) | D11 | W-P1-08, W-P2-09 |
| Remote PC messages, status, frames | `remote_pc.rs` | missing | D12 (see note 3) | W-P2-10 |
| Phones whose screen is broken † | `usb_watch.rs` in the transport; screen shown by the host through scrcpy | missing | none | W-P2-05 |
| Phone volume and brightness | not in `conduit-ffi`: adb shell, as on the Mac (`PhoneLevels.swift`) | missing | D12 | W-P2-11 |

## Contract review (from the Rust side, 2026-12-31)

No contract model exposes a generated type, and no `toString()` prints content (`ContractValue` prints the type name
only). Decisions on the changelog entries are in `BRIDGE-CONTRACT.md`. Members that cannot be built as they are:

1. **Solved 2027-01-02** (`submitPairingCode` takes the link, `readPairingLink` names the phone first). `submitPairingCode` expected 6 digits. The phone's "Pair via code" gives a whole `conduit://pair?…` link
   (address, one-time token, key fingerprint), and the core pairs only from that (`pair_from_uri`). There is no 6-digit
   pairing in the protocol; the 6 digits are the security code shown afterwards. The method can stay as it is if `code`
   may be the link; the pairing page has to accept a pasted link instead of six digits. The link is a secret: never logged.
2. **Solved 2027-01-02** (`startUsbPairing`, then `confirmPairing`; the phone app got a held form of USB pairing, `crates/` did not change). `UsbPairOffer.sas` was required before the user accepts. The core knows the security code only when
   `pair_over_usb` has finished, and the phone asks its own user. Choices: an empty `sas` in the offer and the code in the
   `pairing` stream afterwards, or a split of the core call into two steps (a change to `crates/` and maybe Android).

Buildable, with a limit the UI should know:

3. **`startRemotePc`**: the phone starts Remote PC (`Open`, `ViewStart`). The PC can allow it and wait; it cannot start it.
4. **Solved 2027-01-02:** `createConduitApi()` is async; the window shows a loading or an error screen meanwhile.
5. **App details, launch, stop, uninstall, install, volume, brightness** need adb: USB or an armed ADB bridge. Over plain
   Wi-Fi they fail with an honest code.
6. **`copyAlertOtp`** answers `notFound` for hidden alerts: the core removes the code from redacted ones.
7. **`transferHistory` / `clearTransferHistory`**: the core keeps no ids and cannot clear its list; the host keeps its own.
8. **`surfaceFrames` and `MirrorEngine.native`** need an H.264 decoder (A7, optional): `notSupported` until then.

The core can do these and the contract has no member (candidates for add-only entries): notification reply, action
buttons, open on phone and picture; running-call controls and caller name; ring the phone; thumbnails and app icons; media
queries; phone permissions; the new-phone guide.

## A3 (2027-01-02): what runs on the real platform

`flutter run -d windows` starts the contract app on `RustConduitApi`: D1, D2 (`usbPresence`, `lanEndpoints` and
`setLanEndpoints` still missing), D3 without Bluetooth, and the settings of D14. Every other member answers
`notSupported`, and the pages say "Not available". The app from before the contract, with its alerts, files and mirroring,
is `flutter run -d windows -t lib/legacy_main.dart` until those parts are moved; its pairing goes through the same block.

**USB pairing is switched off** (`USB_PAIRING` in `rust/src/api/usb_offers.rs`): it was tested without a phone only. To
turn it on, install the phone app from this branch, start Conduit with `CONDUIT_USB_PAIRING=1` and check on a real phone:

1. Plug in: the warning comes first, and the phone shows nothing yet.
2. Continue: the same code on both. Before the click, the PC list is empty and the old computer still connects.
3. Codes match: both paired, connected, the old computer refused.
4. Again with Cancel, with "Don't pair" on the phone, with the cable pulled, and with no answer for two minutes: nothing
   saved on either side, and the old computer still connects.
5. With an older phone app: "Update the Conduit app on the phone", and nothing paired.

Not tried yet at all: any real phone, Android 9 to 16, any brand.

Checked 2027-01-02 without a phone: `flutter test` 675 passed, analyzer clean, `conduit_host` 71 and bridge 3 passed, shared
core 535 passed, release build made and opened. Phone app on Windows: 697 of 706 passed; the other 9 (`AndroidVfsBackendTest`,
`CompanionSessionTest` file tests, `PathJailTest`) fail on this PC without the A3 change too. Not run on Linux or CI yet.

## Baseline audit (2026-12-31, Windows 11 x64)

Toolchain: Rust 1.101.0 (MSVC), Visual Studio 2022 Build Tools, Flutter 3.50.1, Dart 3.14.0. No phone was used.

| Gate | Result |
|---|---|
| `flutter analyze` | No issues found |
| `flutter test` | 656 passed |
| `phone-serial.ps1 -SelfTest` | 21 passed |
| `check-toolchain.ps1` | 13 pass, 2 warn (Inno Setup, scrcpy bundle), 0 fail |
| `cargo test --workspace` (shared core) | 535 passed, 1 ignored (531 passed and 3 failed before the fixes below) |
| `conduit_host` tests | 18 passed; after A1: 44 passed, 1 ignored (needs adb; passed by hand with a server of its own); after A2: 63 passed, 7 ignored (they look at the PC itself) |
| A2 checks on this PC (Bluetooth off, no Ethernet port) | adapters: Wi-Fi real, Hyper-V and VPN not offered; made-up phone found over mDNS on loopback; no real phone advertising; one router probe: no answer; Bluetooth: reported as off, so nothing was listened for |
| `conduit_host` check for MSVC | compiles |
| Bridge crate (`windows/rust`) | compiles since A3; before: **did not compile**: `RouteListener`, `StateListener`, `RouteSubscription` are gone from `conduit-ffi` (first job of A3) |
| `build-windows.ps1 -Zip`, smoke run of the inherited app | not run: the bridge has to compile first (A3) |

Two Windows-only fixes in the shared core, **waiting for Pavan's sign-off** (`crates/conduit-transport`):

- `dial.rs`: tying a connection to one network interface had no Windows version, so `set_cable_interface` had no effect.
  It now uses `IP_UNICAST_IF` / `IPV6_UNICAST_IF` (`windows-sys`, already in the tree). Tested on loopback only, not yet
  with a real network cable and phone. Choosing the interface on Windows is A2.
- `manager.rs`, tests only: Windows asks a refusing port again and reports the refusal after about 2 s (measured 2.03 to
  2.05 s), so two tests wait longer there. Known limit, not changed: in the app, a phone that refuses can be reported as
  a timeout when the dial limit is shorter than that.

## Privacy audit (fixtures and docs)

Scanned `windows/` for serial-like tokens, real-looking addresses, phone numbers, e-mail addresses, tokens, network names
and home folders. No e-mail address, phone number, token or network name was found; home folders are placeholders.

- **Fixed (Track A):** `rust/host/src/{adb,creds,discovery,gateway,lan}.rs` now use `TESTSERIAL0000n`, documentation
  addresses, and textbook private addresses where the code under test accepts private ones only.
- **Track B cleanup:** serial-like token: `test/pcmode_adb_test.dart`, `test/pcmode_core_test.dart`,
  `test/scrcpy_camera_test.dart`, `test/scrcpy_command_builder_test.dart`, `test/scrcpy_session_test.dart`. Real-looking
  private address: `test/pcmode_hotspot_test.dart`, `test/pcmode_phone_tasks_test.dart`, `test/scrcpy_session_test.dart`,
  `test/features/home/home_test.dart`, `test/features/home/home_settings_test.dart`, `lib/bridge/fake_scenarios.dart`.

## Known platform questions

- **Phone files in Explorer:** Windows' WebDAV client refuses Basic auth over plain HTTP and is deprecated. The plan is
  the Cloud Files API (W-P3-03, gated).
- **Encrypted mirroring without adb** needs a Media Foundation decoder (W-P3-05, gated). Wireless scrcpy covers Wi-Fi.
- **PC Mode** of the old port was only unit-tested with fakes, never run on Windows or against a phone.

## Track B: the UI on the Bridge Contract (Yashas, updated 2026-12-31)

The new app (`lib/core`, `lib/design`, `lib/shell`, `lib/features/*`) runs on `ConduitApi` only. Status values:
`fake-ready` = complete on FakeConduitApi with tests; `live-verified` needs RustConduitApi (A3) and a phone.
Run it: `flutter run -d windows --dart-define=CONDUIT_FAKE=demo`.

| Feature | UI part | Status | Prompt |
|---|---|---|---|
| W-P0-02 | Bridge Contract v1, FakeConduitApi (25 scenarios), factory, boundary test | done (awaiting Manoj's v1 sign-off, PR #1) | B0 |
| W-P1-09/10 | Shell: title bar over the native frame, pill, status pill, Ctrl+1..6 / Ctrl+, / Ctrl+K, shell events, tray/jump list config; Settings frame; Pixel + Liquid Glass | fake-ready | B1 |
| W-P1-01/11/12 | Home: connection hero, telemetry, quick actions, Now Playing, Send to phone, handoff/share cards; General + Connection settings | fake-ready | B2 |
| W-P1-04 | Alerts and calls, in-app overlay presenter (Focus aware), OTP private copy, generic toast setting; Alerts settings | fake-ready | B3 |
| W-P1-02, W-P2-01/02/04/05 | Phones: roster, code/QR pairing, zero-click USB offer, guided setup, BLE, Hello vault row; About & Diagnostics | fake-ready | B4 |
| W-P1-05/06 | Files (browse, search, transfers, safe names) and Apps (launch, stop, details, uninstall, APK); Files settings | fake-ready | B5 |
| W-P1-07/08, W-P2-06..11 | Mirror, Camera, recording, wireless scrcpy, ADB bridge, PC Mode + app windows + levels, Game Mode notes, Remote PC consent; Mirror settings | fake-ready | B6 |
| W-P2-12 | Command palette, shortcut editor, Theme Studio, accessibility check (4.5:1 in every preset and both looks) | fake-ready | B7 |
| W-P3-13, W-P3-01/02/03/10 (UI) | Activity, first-run setup, Explorer files card, Windows integration rows (honestly off until D15 lands) | fake-ready | B8 |
| B9 | Failure matrix (every FailureCode on every page), release notes draft, docs | done except legacy retirement | B9 |
| B9 | Retire the inherited app (`lib/app`, `lib/ui/screens`, …) and empty `boundary_allowlist.txt` | **waits for A3** (the legacy app is the only real-phone path until RustConduitApi exists) | B9 |
