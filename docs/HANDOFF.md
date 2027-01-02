# Conduit v2: master handoff reference

Audit date: 2026-12-05. Branch `ui/pixelos-expressive` at `a226d77` (Checkpoint 4) plus uncommitted Phase 0
probe work. This file is the deep reference behind `CLAUDE.md` / `AGENTS.md`. Every path, symbol, constant and
count below was read from the repository or measured on this machine during the audit; items that come only from
the user are marked "(user-provided)". Device serials and personal network details are in the git-ignored
`CLAUDE.local.md`, not here.

## Contents

1. Sources of truth and precedence
2. Product identity and design philosophy
3. Repository, branches, worktrees and environment
4. Architecture map
5. Feature inventory (implemented and verified)
6. Protocol, security, ADB and OriginOS 6 reference
7. Bug and known-issues register (7.1 notifications = top priority)
8. Checkpoint history and exact current state
9. Phase 0 baselines
10. Approved optimization and USB Auto-Upgrade plan (Tasks 1-16, decisions, amendments)
11. Probes and tooling reference
12. Exact next steps, in order
13. `.kiro` rule reconciliation
14. Appendix: test-count history and result folders
15. Linux port (architecture, commands, status by phase, gaps)

---

## 1. Sources of truth and precedence

| File | Role |
|---|---|
| `CLAUDE.md` | Claude Code entry point: hard rules and commands. Wins over everything below on rules. |
| `AGENTS.md` | Same rules for other agents. Must stay identical in substance to `CLAUDE.md`. |
| `CLAUDE.local.md` | Git-ignored. Mac/phone hardware, the phone's USB serial, the Arduino serial never to touch, hotspot addresses, Shizuku notes, current pairing state. |
| `docs/HANDOFF.md` | This file. |
| `docs/perf/baseline-2026-12-05.md` | Phase 0 measurements, analysis, mini-pass diagnosis and the Task 5 / ADB-isolation plan amendments (uncommitted). |
| `scripts/probes/results/V2437-OriginOS6.md` | OriginOS 6 probe results P1-P8, Checkpoint 2/3/4 live re-tests (CP2-x, CP3-x, CP4-x) and the PC Mode gate table G1-G9 (git-ignored, local only). |
| `macos/DESIGN.md` | PixelOS Material 3 Expressive design system (Monet tokens, Plus Jakarta Sans, Material Symbols Rounded, shapes, motion, themes, Android companion). |
| `docs/design/dex-stitch/stitch_conduit_pc_mode_interface/*/code.html` | Stitch HTML mock-ups for the PC Mode home screen, app drawer and Quick Settings panel. |
| `README.md` | Slice 1-3.5 era. Still accurate on wire header, WebDAV/Finder mount details (the 90 s webdavfs quota stall and its fix) and build commands, but stale on "every socket is 127.0.0.1", the "Session secret (interim)" section (pairing replaced it in Slice 7.4) and plain `adb install`. |
| `.kiro/steering/{core,rust,swift,kotlin}.md` | Legacy Kiro rules. Partly stale; see section 13. |
| `.agents/tasks/task-pc-mode-checkpoint3/` | Git-ignored notes from an earlier agent (Checkpoint 3 review). Historical only. |

---

## 2. Product identity and design philosophy

Conduit v2 is a local-first, zero-account, zero-telemetry continuity suite: a macOS menu-bar app and an Android
companion (`com.conduit.companion`) that combine Vivo Office Kit-style everyday usability (notifications on the
Mac, clipboard sync, the phone's files in Finder, mirroring, a DeX-grade PC Mode, standalone app windows, the phone
camera as a Mac camera source and recorder) with developer ADB utilities (scrcpy sessions, shell-driven Quick
Settings, tiling, screenshots, an encrypted ADB bridge for stock scrcpy over Wi-Fi).

Principles that shape every change:
- Everything stays between the user's own Mac and phone: USB via `adb forward`, or an encrypted, mutually
  authenticated Wi-Fi link to a paired phone. No servers, accounts, analytics or crash reporting.
- Privacy by construction: content (notifications, clipboard, files, OTPs) never reaches logs or disk; sensitive
  notifications are redacted in Rust before they cross the FFI into Swift.
- Honest UI: say exactly what is missing (Notification access, All Files Access, Local Network privacy, Wireless
  Mode off) instead of pretending.
- OEM reality first: OriginOS 6 behaviours are probed on the real V2437 and recorded as gates before code depends on
  them (`V2437-OriginOS6.md`).
- PixelOS Material 3 Expressive look on both platforms (`macos/DESIGN.md`).

---

## 3. Repository, branches, worktrees and environment

**This checkout is a git worktree.** `.git` contains `gitdir: ~/Developer/conduit-v2/.git/worktrees/conduit-v2-pixel`.
The remote is `origin` on GitHub; push only with the user's OK.

| Branch (2026-12-31) | What it is | Worktree |
|---|---|---|
| `opt/audit-sweep` (current) | all work since the first release; pushed as a backup | `~/Developer/conduit-v2-pixel` |
| `main` (GitHub only) | the releases. Linux came in with pull request 1, squashed (`63987f8`) | none |
| `linux` (GitHub only) | the older Flutter app for Windows and Linux; in no pull request | none |
| `master` | the project before the companion's encryption | `~/Developer/conduit-v2` |
| `ui/stitch-liquid-glass` | an unfinished theme editor and look, nowhere else | none |

Do not touch the sibling worktree.

**Git-ignored** (`.gitignore`): `/target`, `.DS_Store`, `macos/Libs/`, `macos/ConduitFFI/`,
`macos/Conduit/Generated/`, `macos/build/`, `macos/DerivedData/`, `macos/.build/`, `android/.gradle/`,
`android/.kotlin/`, `android/build/`, `android/*/build/`, `android/local.properties`, `*.iml`, `.agents/`,
`CLAUDE.local.md` (added in this audit).

**Toolchain on this Mac (measured):** Xcode 27.2 (27B52), Swift 6.4.2, rustc/cargo 1.100.1, xcodegen 2.49.0,
JDK 17.0.21.1+2 (`~/.local/jdk17`, picked by `scripts/android-env.sh`), Android SDK `~/Library/Android/sdk`,
adb `/opt/homebrew/bin/adb`, AGP 8.7.3, Kotlin 2.0.21, Gradle wrapper 8.9. Shell traps:
`#!/usr/bin/env bash` resolves to MacPorts `/opt/local/bin/bash` 5.3.9, under which `netstat -an -p tcp` prints
nothing; use `lsof`. In zsh, `log` is a builtin; use `/usr/bin/log`.

---

## 4. Architecture map

### 4.1 Rust workspace (`crates/`, 26,269 lines of `.rs`)

Workspace `Cargo.toml`: members protocol, transport, vfs, webdav, ffi; resolver 2; edition 2021;
GPL-3.0-or-later; version 0.1.0. Shared deps: thiserror 2, tokio 1 (rt-multi-thread, net, io-util, time, sync,
macros, process), hmac 0.12, sha2 0.10, hkdf 0.12, chacha20poly1305 0.10, zeroize 1, getrandom 0.2, p256 0.13
(ecdh), subtle 2. Only profile: `[profile.release] lto = true, codegen-units = 1`. No non-test
`.unwrap()`/`.expect()` anywhere in `src/`.

**`conduit-protocol`** (no tokio): `frame.rs` (header, `FrameKind`), `wire.rs` (bounds-checked LE reader),
`error.rs` (`ProtocolError`), `auth.rs` (v3 handshake), `aead.rs`, `ecdh.rs` (P-256), `pairing.rs`, `rpc.rs`,
`notif.rs`, `vfs.rs`, `device.rs` (battery/media/call/theme/clipboard), `clipboard.rs` (shell agent frames + echo
guard), `media.rs` (wireless H.264), `stream.rs` (ADB bridge streams), `share.rs`, `handoff.rs`
(screenshots), `apps_camera.rs`, `lan.rs` (`sys.lan`), `adb_bridge.rs`. Golden vectors in `testdata/*.hex`
(aead_session, app_catalog, client_proof, file_entry, hello_features, mac_theme, media_chunk,
notification_record, pfs_v3_session, phone_theme, screenshot_handoff, server_proof, share_files, stream_frames,
telemetry_snapshot), shared with Kotlin tests.

**`conduit-transport`**: `manager.rs` (`TransportHandle`, connection manager, `race_lan`, client handshake),
`config.rs`, `state.rs` (`ConnectionState`, `Backoff`), `hooks.rs` (`AdbHooks`, `AdbCliHooks`,
`android_usb_serials`, `resolve_phone_serial`, companion state query), `io.rs`, `bridge.rs` (encrypted ADB bridge),
`media.rs` (`MediaQueue`), `clipboard.rs` (Auto-Sync supervisor + `ShellClipboardWatcher`), `telemetry.rs`,
`handoff.rs` (screenshot + share feeds), `apps_camera.rs`, `lan.rs`, `pairing.rs`, `error.rs`,
`notifications/{feed,tracker,sensitive,otp,rpc,mod}.rs`. Integration tests in `tests/`: adb_bridge,
adb_bridge_control, aead, apps_camera, clipboard, lan_failover, lan_status, media_stream, notifications, pairing,
screenshot_handoff, share_handoff, telemetry, tunnel, wifi_only_retry.

**`conduit-vfs`**: `backend.rs` (`VfsBackend`), `path.rs` (jail), `cache.rs` (`CachingVfs`), `transfer.rs`,
`tunnel.rs` (`TunnelVfsBackend`), `memory.rs` (`MemoryVfs` mock), `meta.rs`, `error.rs`.

**`conduit-webdav`**: `server.rs`, `dav.rs`, `http.rs`, `auth.rs`, `locks.rs`, `junk.rs` (16 MiB Finder metadata
store), `encode.rs`; `examples/mock_server.rs`; `tests/loopback.rs` (16 tests).

**`conduit-ffi`**: crate-type `staticlib, cdylib, lib`; bin `uniffi-bindgen` (needs `--features bindgen`); `uniffi = 0.33`
with `default-features = false` plus `tokio` and `macro-scaffolding` (the `bindgen` feature adds `cli` and
`cargo-metadata` for the generator only); proc-macro scaffolding (`setup_scaffolding!`, no UDL). `ConduitClient::new(secret, port,
adb_path, adb_serial)` builds a 2-worker tokio runtime named `conduit-net`. Modules: `lib.rs`, `device.rs`,
`files.rs`, `apps_camera.rs`, `handoff.rs`, `share.rs`, `media.rs`, `adb_bridge.rs`, `pairing.rs`.
`examples/rtt_probe.rs` is the Phase 0 probe (section 11).

FFI surface:
- Free functions: `extract_otp`, `compute_camera_capture_orientation`, `webdav_username`, `parse_pairing_uri`,
  `start_pairing_session` (async), `pair_from_uri` (async).
- `ConduitClient` (async = *): `connect`, `disconnect`, `send_ping`*, `subscribe_session` (one `SessionSnapshot`:
  state, route, epoch, peer, problem; replaced `state`, `connection_problem`, `peer_info`, `subscribe_state`,
  `active_route`, `subscribe_route`, `session_epoch` in the 2026-12 audit sweep), `shutdown`,
  `is_shut_down`, `stop_usb_watch`, `probe_now` (wake probe, R-06), `set_route_hold`, `usb_presence`,
  `subscribe_usb_presence`, `set_lan_endpoints`, `set_transport_mode`, `transport_mode`, `set_hide_sensitive_apps`, `hide_sensitive_apps`, `subscribe_notifications`,
  `list_notifications`*, `reply_notification`*, `invoke_notification_action`*, `dismiss_notification`*,
  `get_permissions`*, `get_lan_status`*; `subscribe_telemetry`, `get_telemetry`*, `set_mac_theme`*,
  `clip_set_text`*, `clip_get_text`*, `clip_set_image`*, `clip_get_image`*, `media_control`*, `player_command`*, `player_icon`*, `call_control`*,
  `ring_start`*, `ring_stop`*, `set_clipboard_autosync`, `subscribe_clipboard`; `vfs_list`*, `vfs_stat`*,
  `vfs_mkdir`*, `vfs_rename`*, `vfs_delete`*, `vfs_storage_summary`*, `vfs_download_file`*, `vfs_read_file`*
  (16 MiB cap), `vfs_upload_file`*, `vfs_transfer_history`, `media_query`*, `media_thumbnail`*,
  `vfs_search`* (2026-12-06),
  `start_webdav_mount_server`, `stop_webdav_mount_server`; `list_apps`*, `fetch_app_icons`*,
  `get_camera_sensors`*, `set_camera_orientation_watch`*, `subscribe_camera_orientation`,
  `set_phone_torch`*, `get_phone_torch`* (2026-12-06);
  `set_screenshot_handoff`*, `subscribe_screenshots`; `subscribe_shares`, `handoff_open_url`*,
  `handoff_open_file`*, `handoff_download_shared`* (2 MiB chunks), `handoff_release_shared`*;
  `start_wireless_camera`*, `update_wireless_camera`*, `stop_wireless_camera`*, `start_wireless_mirror`*,
  `send_wireless_input`*, `stop_wireless_mirror`*, `request_wireless_keyframe`*, `subscribe_video_frames`;
  `adb_bridge_info`, `subscribe_adb_bridge`, `adb_bridge_set_enabled`*, `adb_bridge_arm`*, `adb_bridge_disarm`*,
  `start_adb_bridge`*, `stop_adb_bridge`, `adb_bridge_local_port`, `set_adb_bridge_serial`.
- Objects: `PairingSessionHandle` (`uri`, `cancel`, `await_result`*); subscriptions with `cancel()`
  (Route, Notification, State, Telemetry, Clipboard, Screenshot, Share, CameraOrientation, Video (also on Drop),
  AdbBridge).
- Callback traits (`with_foreign`): `StateListener`, `RouteListener`, `NotificationListener`, `TelemetryListener`,
  `ClipboardListener`, `ScreenshotListener`, `ShareListener`, `CameraOrientationListener`,
  `VideoFrameListener` (`on_video_frame`, `on_stream_state`), `AdbBridgeListener`.
- `ConduitError`: InvalidArgument, NotConnected, Timeout, Transport, Remote{status}, NotFound, PermissionDenied,
  Conflict, FileSystem, FocusRequired. `ConnectionProblem`: LocalNetworkBlocked, NoLanAddress,
  PhoneUnreachable, ConnectionRefused, AuthRejected, UsbUnavailable, PausedOnPhone, TurnedOffOnPhone, Other.

**The six per-session feeds** (since the audit sweep they share one runner, `session_feed.rs`, which reads
`handle.subscribe_session()` and re-arms once per session epoch):

| # | Location | Feed | On state change |
|---|---|---|---|
| 1 | `conduit-transport/src/notifications/feed.rs:36` | `run_feed` | `tracker.begin_session()`; resync `notif.list` on Active |
| 2 | `conduit-transport/src/handoff.rs:48` | `ScreenshotFeed::run` | re-sends `handoff.set_screenshot_watch(true)` on Active; `Offline` when leaving |
| 3 | `conduit-transport/src/handoff.rs:148` | `ShareFeed::run` | `Offline` when leaving Active |
| 4 | `conduit-transport/src/apps_camera.rs:75` | `CameraOrientationFeed::run` | `Offline` when leaving Active (caller re-watches) |
| 5 | `conduit-transport/src/telemetry.rs:150` | `TelemetryFeed::run` | `telemetry.get(true)` on Active and on lag; clears artwork, `Offline` when leaving |
| 6 | `conduit-ffi/src/media.rs:334` | `run_state_feed` | synthesizes Stopped/Disconnected for the last stream when leaving Active |

### 4.2 macOS app (`macos/`)

Build: `project.yml` (bundle prefix `com.conduit`, macOS 13.0, `SWIFT_VERSION 6.0`, `CODE_SIGNING_ALLOWED NO`,
`CODE_SIGN_IDENTITY -`). Targets `ConduitScrcpy` (static lib, `Conduit/Scrcpy`), `ConduitHelpers` (static lib,
`Conduit/Helpers`), `Conduit` (app, `PRODUCT_BUNDLE_IDENTIFIER com.conduit.mac`, hardened runtime off,
`-lconduit_ffi`, NetFS). Scheme `Conduit` runs Debug and **has no test action**. `Package.swift` (tools 6.0,
`.macOS(.v13)`) mirrors it and defines the only test targets `ConduitScrcpyTests` and `ConduitHelpersTests`
(fixtures in `Tests/ConduitHelpersTests/Fixtures/V2437-OriginOS6/`). `Conduit/Info.plist`: `LSUIElement` true,
`NSLocalNetworkUsageDescription`, `NSBonjourServices = [_conduit._tcp]`, version 0.1.0 (1); no camera/mic usage
strings; no entitlements file. `Conduit/Generated/conduit_ffi.swift` (11,187 lines) is generated.

Shell and state:
- `main.swift` sets `.accessory` activation policy. `AppDelegate.swift` (693 lines) owns every store, builds the
  status menu (header; hidden "Local Network access denied" and "Wireless Mode is off on the phone: USB only"
  hints; Open Workspace; Connect/Disconnect; Connection Mode submenu Auto (USB Preferred) / USB Only / Wi-Fi Only;
  Pair Phone via QR; Pair via Code; Unpair (the phone in use); Mount in Finder; Mirror
  Screen; PC Mode; Phone Camera; Record Phone Camera; Arm Wireless scrcpy; Ring Phone; Auto-Sync Clipboard; Photo
  & Screenshot Popups; Auto-Copy Photos & Screenshots; Floating Alerts; Hide Sensitive Apps; Quit) and the main
  menu (App, Edit, Go, Phone, Window). Every store's `onChange` calls `storeDidChange()` = `refresh()` +
  `pcModeTaskbar.refresh()` + `environment.notifyChanged()`.
- `AppEnvironment.swift`: `ObservableObject` holding all stores; forwards `objectWillChange` from fileBrowser,
  theme, pairing, lanDiscovery, handoff, wireless, wirelessScrcpy; computes `streamRoute`, `isPhoneHotspotLink`,
  `adbReachable`, `canRecordCamera`.
- `WorkspaceWindowController.swift`: 1120x740 window (min 960x640), `NSHostingController(WorkspaceView)`,
  `isReleasedWhenClosed = false`. `UI/WorkspaceView.swift` + `UI/PixelFloatingNavPill.swift`: sections Home,
  Files, Apps, Alerts, Mirror & Camera, Activity (⌘1-⌘6; `Helpers/AppWindows.swift`). Settings is its own window
  (`SettingsWindowController.swift`, ⌘, or the gear on Home). Both share `ConduitWindowController` and
  `UI/PixelWindowRoot.swift` (palette, ambient background, motion).
- Home and Now Playing: `UI/HomeView.swift`, `UI/Home/`, `NowPlayingArtStore.swift` (pictures in memory only),
  rules in `Helpers/HomeLayout.swift` and `Helpers/NowPlayingArt.swift`.
- Connection: `TunnelModel.swift`, `SessionSecretStore.swift`, `PairingController.swift`, `PairingQRPanel.swift`,
  `LanDiscoveryController.swift`, `AdbTarget.swift`, `AdbRunner.swift`, `Helpers/AdbDeviceList.swift`,
  `Helpers/LanEndpointHelpers.swift`.
- Feature files: see section 5.2. Full per-file line counts are in the audit transcript; key sizes:
  `AppDelegate` 693, `LanDiscoveryController` 737, `PcModeController` 674, `PcModeTaskbarController` 825,
  `HomeView` 983, `FilesView` 839, `MirrorCameraView` 876, `PixelComponents` 1003.

### 4.3 Android companion (`android/`)

`app/build.gradle.kts`: namespace/applicationId `com.conduit.companion`, compileSdk 35, minSdk 28, targetSdk 35,
versionCode 1 / versionName 0.1.0, Java/JVM 17, Compose on. Build types: `debug`; `release`
(`isMinifyEnabled = true`, `proguard-android-optimize.txt` + `proguard-rules.pro`, **no signingConfig**);
`optimized` (`initWith(release)`, debug signing, `matchingFallbacks += release`). No `isShrinkResources`, no ABI
filter. `gradle.properties` has no R8 keys (full mode is already the AGP 8.x default). Dependencies: core-ktx
1.13.1, appcompat 1.7.0, material 1.12.0, zxing core 3.5.3, Compose BOM 2025.04.01 (ui, foundation, animation),
activity-compose 1.10.1, profileinstaller 1.4.1, `compileOnly(project(":hidden-stubs"))`, junit 4.13.2.
`proguard-rules.pro` keeps `ShellClipboardAgent.main(String[])`. `hidden-stubs` is a compile-only
`android.content.IContentProvider` stub.

Manifest (`app/src/main/AndroidManifest.xml`):
- Permissions: INTERNET, ACCESS_NETWORK_STATE, ACCESS_WIFI_STATE, FOREGROUND_SERVICE,
  FOREGROUND_SERVICE_CONNECTED_DEVICE / _CAMERA / _MEDIA_PROJECTION, CHANGE_NETWORK_STATE, POST_NOTIFICATIONS,
  CAMERA, READ_PHONE_STATE, ANSWER_PHONE_CALLS, MANAGE_EXTERNAL_STORAGE, READ_MEDIA_IMAGES/VIDEO/AUDIO,
  READ_EXTERNAL_STORAGE (max 32). Features camera/telephony not required. `<queries>`: MAIN/LAUNCHER only.
  `allowBackup=false`.
- Components: `MainActivity` (launcher), `QrPairActivity`, `DesktopActivity` (SECONDARY_HOME, singleTask,
  affinity `com.conduit.companion.desktop`), `DesktopLaunchActivity` (`permission=DUMP`), `ShareHandoffActivity`
  (SEND / SEND_MULTIPLE), `ClipboardPushActivity`, `MirrorConsentActivity`, `CameraStreamActivity`,
  `ClipboardPushTileService` (QS tile), `NotificationRelayService` (`BIND_NOTIFICATION_LISTENER_SERVICE`, no
  filter meta-data), `CompanionService` (`permission=DUMP`, `connectedDevice|camera|mediaProjection`),
  `ConduitInputAccessibilityService`, FileProvider `${applicationId}.share`, `CompanionStateProvider`
  `${applicationId}.state` (DUMP), `ClipImageProvider` `${applicationId}.clip`.

Sources (`app/src/main/java/com/conduit/companion/`, 69 Kotlin files + `ShellContext.java`; `ui/` 14 Compose
files). Largest: `CompanionService.kt` 1007, `PairingProtocol.kt` 742, `TelemetryBridge.kt` 633,
`QrPairActivity.kt` 558, `CompanionSession.kt` 445, `ScreenshotObserverBridge.kt` 417. Tests:
`app/src/test/java/com/conduit/companion/`, 44 files, 306 `@Test`. No `src/androidTest`.

### 4.4 Scripts (`scripts/`)

| Script | Purpose |
|---|---|
| `build-rust-ffi.sh [--dev]` | builds `conduit-ffi` (default universal release, `--dev` host debug), `lipo` into `macos/Libs/libconduit_ffi.a`, generates Swift bindings + header + modulemap from the dylib |
| `build-scrcpy.sh` | clones scrcpy v5.0.1 (network at build time) into `macos/.build/scrcpy-src`, applies the patches (each is explained in the script), builds with meson/ninja, stages `macos/.build/scrcpy/scrcpy-conduit` + Homebrew's `scrcpy-server`; warns and exits 0 if tools are missing |
| `run-macos.sh [--release]` | xcodegen, FFI (`--dev` unless `--release`), scrcpy, `xcodebuild ... CODE_SIGNING_ALLOWED=NO`, stages `macos/.build/Conduit.app`, bundles scrcpy, signs ("Conduit Local Dev" > "Apple Development" > ad-hoc, `--timestamp=none`), checks Info.plist is bound, quits the old app, cleans stale LaunchServices entries, opens the app |
| `android-env.sh` | sourced; sets `JAVA_HOME` (JDK 17) and `ANDROID_HOME`/`ANDROID_SDK_ROOT` |
| `test-all.sh` | `cargo test --workspace`, Android `testDebugUnitTest assembleDebug`, FFI + xcodegen + xcodebuild Debug build. Skips with `SKIP_ANDROID=1` / `SKIP_MACOS=1`. Does **not** run `swift test`. |
| `build-android-symbols.py` | subsets the Mac's Material Symbols Rounded variable font for Android (code points, FILL/wght/opsz/GRAD axes kept) into `res/font/material_symbols_rounded.ttf` (152,960 B) and generates `ui/PixelIconCodepoints.kt`, from a **hard-coded `ICONS` list** (69 names); unknown names abort. Needs fontTools. |
| `import-ghostty-themes.py [THEMES_DIR]` | builds `macos/Conduit/Resources/Themes/terminal-themes.json` (819 themes) |
| `webdav-mount-check.sh [127.0.0.1\|localhost] [name]` + `.swift` | mounts the mock WebDAV phone through NetFS like the app and checks mount time < 2 s, auth, read/write, name, token not in argv, clean unmount (`CONDUIT_MOCK_TUNNEL=1` for the full stack) |
| `probes/pc-mode-probe.sh` | OriginOS PC Mode / App Window probe; `SERIAL` required; `MODE=full\|extra\|toggle\|p4\|ime\|desktop\|launcher\|latency\|cp4`; restores the settings it changes |
| `probes/perf-baseline.sh` | Phase 0 performance probe (section 11) |
| `scrcpy-runtime-rotation.patch` | SIGUSR1/SIGUSR2 rotate the window at runtime |
| `scrcpy-camera-record-clock.patch` | fixes camera+mic MP4 timelines (CLOCK_BOOTTIME vs CLOCK_MONOTONIC, >1 s skew) |
| `scrcpy-tunnel-backlog.patch` | adb-reverse listen backlog 1 -> 3 (video+audio+control on macOS) |

---

## 5. Feature inventory (implemented and verified)

"Verified" means unit/integration tests plus the live checks recorded in commit messages and
`V2437-OriginOS6.md`. Where a feature has an untested corner, it is listed in section 7.4.

### 5.1 Connection, pairing and security

- **Encrypted tunnel** (Slices 1, 7.3, 7.4, 7.5). `TransportHandle` keeps one Control session alive. USB path:
  `adb -s <serial> forward tcp:27777 tcp:27777`, query `content://com.conduit.companion.state/state` (refuses to
  start the service when the phone says `off` or `paused`), `am start-foreground-service -n
  com.conduit.companion/.CompanionService`, dial `127.0.0.1:27777`, v3 handshake, `sys.hello`. LAN path: race the
  ordered endpoint list (250 ms stagger, 2 s per dial), same handshake. Every post-auth frame is
  ChaCha20-Poly1305 with the 12-byte header as AAD. Heartbeat: Mac PING every 5 s, 10 s liveness timeout; the phone
  answers PING and drops a silent Mac after 15 s (`READ_TIMEOUT_MS`). Backoff 250 ms -> 5 s.
  Files: `crates/conduit-transport/src/manager.rs`, `hooks.rs`, `config.rs`, `state.rs`, `io.rs`;
  `crates/conduit-protocol/src/{auth,aead,ecdh,frame}.rs`; `CompanionService.kt`, `SessionAuth.kt`,
  `AeadSession.kt`, `ProtocolCodec.kt`, `CompanionSession.kt`; `macos/Conduit/TunnelModel.swift`.
- **Transport modes** Auto (USB Preferred, default), USB Only, Wi-Fi Only (status menu + Settings). Persisted in
  UserDefaults `conduit.transportMode`. Auto fails over USB -> Wi-Fi when the USB session dies; it **never moves
  back to USB** while Wi-Fi is alive (plan Phase 1 fixes this).
- **QR / code pairing** (Slice 7.4/7.5). `conduit://pair?v=1&host=&port=&tok=<32B hex>&fp=<sha256 of responder
  pub>&name=`; PAIR_HELLO -> PAIR_CHALLENGE -> PAIR_CONFIRM -> PAIR_OK/ERR; P-256 ECDH + HKDF gives
  `session_key` (32 B) and `peer_id` (16 B, hex) from the same expansion, plus a 6-digit SAS. TTL 120 s, 3 failed
  attempts, 3 s reads. QR flow: the Mac listens on a chosen LAN interface (`LanHostInspector.pairingInterfaceOptions`,
  Wi-Fi first) and the phone scans (`QrPairActivity` + `PairingClient`, Camera2 + zxing core, pinned to the
  matching Wi-Fi/hotspot interface). Code flow: the phone listens (`PairingServer`, 127.0.0.1 by default) and the Mac
  reaches it with `adb forward`. Storage: Mac Keychain generic password `com.conduit.mac.session` /
  `paired-device` (`kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`, payload `CNDT` v1/v2 with lastLanHost);
  phone `SecureKeyStore` (Android Keystore AES-GCM alias `conduit_v3_session_master`, `session.key.enc`, mode 0600).
  Unpair wipes both sides and revokes the ADB bridge. Files: `crates/conduit-protocol/src/pairing.rs`,
  `crates/conduit-transport/src/pairing.rs`, `crates/conduit-ffi/src/pairing.rs`,
  `macos/Conduit/{PairingController,PairingQRPanel,SessionSecretStore}.swift`, `PairingProtocol.kt`,
  `PairingClient.kt`, `PairingSessionManager.kt`, `QrPairActivity.kt`, `SecureKeyStore.kt`.
- **Phone kill switches** (2026-12-03): Disconnect pauses (phone answers reconnects with AUTH_ERR 4 Paused; Mac
  shows PausedOnPhone), Conduit off persists (`user_disabled`; Mac's adb hook will not restart it).
- **LAN discovery and `sys.lan`** (Checkpoint 4 hotspot fix). Candidates in `LanDiscoveryController`: Bonjour
  `_conduit._tcp` (TXT must be `v=3` and `id=<paired peer id>`), the phone's `sys.lan` hosts (asked on connect and
  every 30 s; last answer kept for failover), last known host, the Mac's Wi-Fi gateway (always appended because
  mDNS goes quiet on Android hotspots); addresses on a connected subnet first. `sys.lan` reports Wireless Mode,
  listener state, port and up to 4 private IPv4s, hotspot/Wi-Fi first (section 6.6). The status menu says
  "Wireless Mode is off on the phone: USB only" when it is.
- **Local Network privacy**: an `EHOSTUNREACH`/`ENETUNREACH`/`EPERM` dial on a connected network, or a Bonjour
  `PolicyDenied`, shows the "Local Network access denied" warning instead of "Connecting…".

### 5.2 macOS features

| Feature | Files | How it works |
|---|---|---|
| Mirror Mode | `ScrcpySessionManager.swift`, `Scrcpy/ScrcpyCommandBuilder.swift`, `Scrcpy/ScrcpyConfig.swift`, `UI/MirrorCameraView.swift`, `ScrcpyWindowLocator.swift`, `Helpers/ScrcpyOutput.swift` | One scrcpy process per `ScrcpySessionKey` (`.screen`, `.desktop`, `.camera`, `.app(pkg)`), spawned off-main with `AdbTarget.streamingSerial`. Presets: balanced 1920/60/8 Mbit/s h264 (default), sharp native/60/16 Mbit/s h265, lowLatency 1280/60/4 Mbit/s, wifi 1600/60/6 Mbit/s (applied automatically on the bridge to an untouched Balanced; a picture the user chose is capped at 16 Mbit/s there). Bit-rate slider 4-24 Mbit/s, FPS 30/60/90/120, Stay Awake, Turn Screen Off. Prefers the bundled `scrcpy-conduit` (runtime rotation) over Homebrew. Removes `SDL_MAC_BACKGROUND_APP` from the environment (lines ~469-480). |
| PC Mode | `PcModeController.swift`, `FreeformSettingsGuard.swift`, `Helpers/DesktopDisplayPlanner.swift`, `PhoneTaskClient.swift`, `Helpers/PhoneTasks.swift`, `Helpers/PhoneShellCommand.swift`, `PcModeTaskbarController.swift`, `PcModeTaskbarPanels.swift`, `PcModeTrayController.swift`, `PcModeTilingController.swift`, `Helpers/TileEngine.swift`, `UI/PcMode/*`; Android `DesktopActivity.kt`, `DesktopLaunchActivity.kt` | `FreeformSettingsGuard` journals the phone's `enable_freeform_support` / `force_desktop_mode_on_external_displays` per `ro.serialno` (UserDefaults `conduit.pcMode.settingsJournal`), sets `1`/`0` for the session, restores on stop, unexpected exit, quit and next launch (crash recovery). scrcpy `--new-display=WxH/dpi --no-vd-system-decorations` (density 0.75 x 160 dpi per Mac px/pt), then `set-ignore-orientation-request true` + `set-display-windowing-mode -d <id> 5`; the Conduit desktop is started as home (`--activityType 2`). Window poll every 1 s (USB) / 1.5 s (bridge) via `am stack list`. 48 pt docked 3-zone taskbar (App Drawer, Back/Home/Overview, pinned + running apps, layout switcher; bell, route+battery pill, clock, Quick Settings). Window controls independent of OriginOS captions (Minimize/Restore, Maximize/Restore Size, Snap, Monocle, Close). Tiling: 50/50, 60/40, Master+Stack, 2x2, Monocle, one batched `cmd activity task resize`, Auto-Tile, drag > 8 px -> Floating, one `task resizeable` retry, one resend for portrait-locked offsets. Quick Settings: Wi-Fi, Mobile Data, Bluetooth, Airplane, Ringer, DND, Location with ~95 ms read-back (Wi-Fi/airplane changes ask first on a Wi-Fi link, refused on a hotspot link), Screenshot, Screen Off, Clipboard Sync, Mount, Auto-Tile, QR Scanner, Alerts, volume -/+. Right-click binding Context Menu (`++++:bhsn`, default) or Back. PC Mode bit rate 16 Mbit/s h264 60 fps, capped to 8 Mbit/s on the bridge (`ScrcpyDesktopOptions.bridgeBitRate`, `tunedForBridge()`). |
| Keep Phone Screen Off | `PcModeController.setScreenOff`, `PhoneQuickActions.toggleScreenOff`, `ScrcpyScreenOptions.screenOff` | Three mechanisms: PC Mode uses `cmd display power-off 0` (journaled, restored with `power-reset 0`; `power-on` does not exist on Android 16); the Mirror shortcut, its switch and a double-tap on the home screen go through scrcpy (`MirrorPanelController`, 10.7j, 10.7k) and are undone when the mirror closes and at quit; Mirror's option adds `--turn-screen-off`. |
| Standalone App Windows | `AppWindowController.swift`, `ConduitWindowTitle` in `Scrcpy/ScrcpyConfig.swift`, `UI/AppsView.swift` | Apps tab > Open in Window: `--new-display --start-app=<pkg>` on a phone-sized display, then `cmd window set-display-windowing-mode -d <id> 1` as soon as the display id appears, with read-back (gate G2c; never touches FreeformSettingsGuard). Defaults `--keyboard=uhid --mouse=sdk --mouse-bind=++++:bhsn --display-ime-policy=local`, title `Conduit · <App Name>`. Double-click on Open is ignored as a Stop; close finishes before reopen. |
| Phone sound on the Mac | `PhoneSoundController.swift`, `Helpers/PhoneSound.swift` (the rules), `UI/Home/SoundOutputButton.swift` | The output button beside the player's app name: the phone or this Mac. The Mac is a scrcpy session of its own (`.sound`): `--no-video --no-window --no-control --require-audio --audio-codec=raw --audio-buffer=200`, the phone's 48 kHz 16-bit mix uncompressed. It takes adb (USB or the bridge), silences the phone meanwhile, survives a drop of up to 2 minutes and is not remembered across launches. Every scrcpy stream forwards **all** of the phone's sound, so with the Mac chosen a window opens with `--no-audio`. **Over the bridge every window does**, and `.sound` runs for as long as such a window is open, whatever was chosen; picking the phone meanwhile holds until those windows are closed. A Mirror that records keeps its own sound. On USB a window still plays its own, so two of them double it (open). scrcpy starts are kept 2 s apart (`Helpers/LaunchSpacing.swift`): starts less than a second apart failed 3 times in 6, likely because each copies its server to the same file on the phone, which is deleted 0.75 to 1.4 s later |
| Cross-mode coexistence | Checkpoint 4 Task 13 | App Windows, Mirror, Camera and PC Mode run side by side and close independently (CP4-5). |
| Unified shortcuts | `Helpers/KeyboardShortcuts.swift`, `Helpers/ShortcutStore.swift` (`conduit.shortcuts.v1`, overrides only), `ShortcutCoordinator.swift`, `HotkeyCenter.swift` (Carbon, active scope only), `UI/KeyboardShortcutsSection.swift`, `WorkspaceCommands.swift` | Defaults: ⌘1 Home, ⌘2 Files, ⌘3 Apps, ⌘4 Alerts, ⌘5 Mirror & Camera, ⌘6 Settings, ⌘, Open Settings, ⌘F Focus Search, ⌘R Refresh, ⌘M Toggle Mirror (Window > Minimize gives up ⌘M). Mirror Mode: ⌃⌥B Back, ⌃⌥H Home, ⌃⌥R Recents, ⌃⌥Q Stop. PC Mode: ⌃⌥←/→ snap, ⌃⌥↑ Monocle, ⌃⌥1-5 layouts, ⌃⌥J/K focus next/previous, ⌃⌥W close, ⌃⌥Space App Drawer. Everything else is an unassigned slot. Conflict checker, in-place recorder in Settings, reserved macOS combos. Keyboard-focusable Pixel controls. |
| Camera + Camera Recording | `CameraController.swift`, `CameraRecordingController.swift`, `Helpers/CameraRecording.swift`, `UI/CameraRecordingPanel.swift`, `Scrcpy/CameraDisplayRotation.swift` | scrcpy `--video-source=camera`; Auto orientation rotates in place (SIGUSR1/2). Recording `--record` MP4 (AAC) or MKV (Opus), Phone Mic or muted, default `~/Movies/Conduit/Conduit-Camera-YYYY-MM-DD-HHmmss.<ext>`. Stop = SIGINT, wait up to 3 s, then SIGTERM, SIGKILL; file verified; quit waits (`.terminateLater`). Status menu shows "● Stop Camera Recording · MM:SS · MB". |
| Wireless scrcpy (encrypted ADB bridge) | `WirelessScrcpyController.swift`, `Helpers/WirelessScrcpyHelpers.swift`, `PhoneStreamRoute` in `Helpers/AnnexB.swift`; Rust `bridge.rs`; Android `AdbBridge*.kt` | Arm (cable): phone switch on, `adb tcpip` to a random 49152-65535 port (reuses one already listening; replaces 5555). Off the cable: loopback proxy, `adb connect 127.0.0.1:<port>`, used only after `ro.serialno` matches. Disarm `adb usb` (USB or through the bridge). Idle Auto-Disarm off/30 min/2 h. Route priority usbScrcpy > bridgeScrcpy > wirelessH264 > unavailable. Bridge tuning `--keyboard=uhid --video-buffer=50 --audio-buffer=80`. |
| No-adb mirror (was "Wireless H.264 fallback") | `WirelessMediaController.swift`, `VideoToolboxDecoder.swift`, `WirelessVideoWindowController.swift`, `Helpers/LiveTouch.swift`, `Helpers/StreamStats.swift`; Android `WirelessCameraStreamer.kt`, `WirelessMirrorStreamer.kt`, `WirelessMediaCoordinator.kt`, `H264SurfaceEncoder.kt`, `LiveInput.kt`, `StrokePlanner.kt` | Camera / MediaProjection -> H.264 (encoder profile, VBR, 10 s IDR + IDR on loss) -> `FrameKind::Media` on the control session -> `MediaQueue` (12 frames / 12 MiB, drop-oldest P-frames, IDR request every ≤500 ms) -> VideoToolbox (no low-power flag). Live touch / trackpad / wheel input over `media.touch` / `media.scroll` (`CAP_LIVE_INPUT`). Never chosen automatically (2026-12-13); started by hand from the Mirror tab ("Try the no-adb mirror (beta)") until it meets the plan's targets (10.7f). |
| Live notifications | `NotificationStore.swift`, `FloatingToastController.swift`, `UI/AlertsView.swift`, Home "recent alerts", `UI/PcMode/NotificationsPopoverView.swift` | See 7.1 for the full pipeline. Non-activating top-right NSPanel toasts (max 4) with Copy code, Reply, actions, Open on Phone, Dismiss. "Floating Alerts" and "Hide Sensitive Apps" toggles. |
| Clipboard sync | `ClipboardController.swift` (`clipboardAutoSync`); Rust `clipboard.rs`; Android `ShellClipboardAgent.kt`, `ShellContext.java`, `ClipboardBridge.kt` | Mac -> phone: 0.75 s pasteboard poll, `clip.set_text/image`. Phone -> Mac: `adb -s <serial> exec-out app_process ... ShellClipboardAgent` as UID 2000 streams `0x434C` frames; works over the bridge serial too; echo guard (5 s TTL). Concealed/transient pasteboard items are skipped. |
| Screenshot / photo handoff | `ScreenshotHandoffController.swift`, `ScreenshotPreviewPanel.swift`; Android `ScreenshotObserverBridge.kt` | Phone MediaStore observer -> `handoff.screenshot` push with a ≤64 KiB preview; bottom-right panel; optional auto-copy (16 MiB cap). |
| Share handoff | `HandoffController.swift`, `HandoffToastPanel.swift`, `UI/SendToPhoneSheet.swift`, `Helpers/HandoffHelpers.swift`; Android `ShareHandoffActivity.kt`, `ShareStaging.kt`, `ShareHandoff.kt` | Phone share sheet -> Mac (URL/text/files/clipboard; files into `~/Downloads/Conduit/`); Mac -> phone URL open or upload to `/Download/Conduit` + open. |
| Files + Finder mount | `FileBrowserStore.swift`, `UI/FilesView.swift`, `MountManager.swift`; Rust `conduit-vfs`, `conduit-webdav`; Android `AndroidVfsBackend.kt`, `PathJail.kt`, `MediaStoreBridge.kt` | Browse, media categories, thumbnails, upload/download (256 KiB chunks, 4 reads in flight; uploads serial). Mount: WebDAV on `127.0.0.1:<ephemeral>`, Basic auth user `conduit` + per-start 32-byte token, NetFS in-process mount at `/Volumes/<device>`, ejected 2 s after the tunnel drops. Quota properties hidden from webdavfs on purpose (README Slice 3.5). |
| App Catalog | `AppCatalogStore.swift`, `UI/AppsView.swift`, `PhoneAppLauncher.swift`; Android `AppsBridge.kt` | `apps.list` + `apps.icons` (96x96 PNG, phone LRU 4 MiB); Mac disk cache `~/Library/Application Support/Conduit/AppIcons/<device>/<pkg>.png`; open via `adb shell monkey -p <pkg> -c android.intent.category.LAUNCHER 1`. |
| Telemetry | `TelemetryStore.swift`; Android `TelemetryBridge.kt`, `PhoneThemeBridge.kt` | Battery (push gate ≥2 s, level/charging/source only), Now Playing (+ artwork JPEG ≤96 KiB), opt-in call awareness (idle/ringing/off-hook, answer/end), Ring Phone, phone Material You palette. |
| ThemeStudioCard / theme system | `UI/ThemeStudioCard.swift`, `UI/PixelTheme/*` (`PixelThemeStore`, `PixelPalette`, `ThemeLibrary`, `WallpaperThemeSource`), `Helpers/{TerminalTheme,ThemeColor,ThemeRoles}.swift`, `Resources/Themes/terminal-themes.json` | Monet seed presets (pixel_blue, sage, terracotta, lavender, monochrome), dynamic sources (wallpaper, phone, now playing), 819 bundled Ghostty terminal themes with search and Dark/Light filter, user theme files and pywal, Light/Dark/System; the Mac palette is pushed to the phone (`theme.set`, "Match Mac"). |
| Settings | `UI/SettingsView.swift` | header, pairing, Wireless scrcpy, ThemeStudioCard, phone permissions checklist, preferences, PC Mode, Keyboard Shortcuts, tools (scrcpy/adb paths), About. ⌘F jumps to the shortcut search. |
| Phone quick actions | `PhoneQuickActions.swift` | Back/Home/Recents, volume keys, screenshot to clipboard, screen off, system toggles, ringer cycle; results in a bottom-left non-activating toast. |

### 5.3 Android companion features

- `CompanionService` foreground service (`connectedDevice` always; `camera` / `mediaProjection` only while a
  wireless stream runs): accept loop, `LanAccessGuard`, `SessionAuth`, role dispatch (Control ->
  `CompanionSession`; AdbBridge -> `AdbBridgeSession`), `swapSession`, pause/off, network rebind on Wi-Fi/
  Ethernet/AP/tether events (750 ms debounce), NSD advertising, `sys.lan`, hello capabilities
  (`CAP_SESSION_ROLES | CAP_ADB_BRIDGE`).
- `NotificationRelayService`: listener, live pushes, `notif.*` RPCs (see 7.1).
- VFS + MediaStore + share staging; screenshot observer; telemetry; ring; theme; clipboard (in-app pull plus the
  shell agent); app catalog; Camera2/MediaProjection streamers; opt-in input accessibility service.
- PC Mode desktop: `DesktopActivity` (procedural monochrome wave wallpaper, clock/date, `Conduit · <model>` pill;
  swallows Back) and `DesktopLaunchActivity` (DUMP-guarded launch-with-bounds trampoline).
- Compose UI (PixelOS design): floating nav pill Home / Connect / Access / Settings, status pill, toggle tiles,
  pairing code box, QR pairing screen, Wireless scrcpy kill switch card, theme options Match Mac / Material You /
  Pixel Blue, Restricted Settings guidance for Notification access. `MainActivity` polls status every 1 s while
  resumed (`REFRESH_MS`). Font subset via `scripts/build-android-symbols.py`.
- `optimized` build type: release code (R8, AOT Compose via profileinstaller), debug-signed.

---

## 6. Protocol, security, ADB and OriginOS 6 reference

### 6.1 Wire framing

Header, 12 bytes little-endian: `magic u16 (0x4332) | flags u8 | kind u8 | stream_id u32 | payload_len u32`.
Golden PING for stream 7: `32 43 00 05 07 00 00 00 00 00 00 00`. `MAX_PAYLOAD` 9 MiB (8 MiB clipboard image +
slack), `TAG_LEN` 16, `MAX_WIRE_PAYLOAD = MAX_PAYLOAD + 16`, handshake frames ≤256 B. Flags: `0x01` FLAG_PROOF
(second AUTH_HELLO), `0x02` FLAG_ENCRYPTED (required post-auth).

`FrameKind`: 1 AuthHello, 2 AuthChallenge, 3 AuthOk, 4 AuthErr, 5 Ping, 6 Pong, 7 RpcRequest, 8 RpcResponse,
9 Push, 10 PairHello, 11 PairChallenge, 12 PairConfirm, 13 PairOk, 14 PairErr, 15 Media, 16 Stream.

RPC: request `method:str | body` (stream_id = request id), response `status:u16 | body`, push (stream_id 0)
`topic:str | body`. Status codes 200, 400, 403, 404, 409, 410, 413, 416, 500, 503, 507.

### 6.2 Handshake and encryption (Protocol v3)

- AUTH_HELLO `version(3) || cn[16] || client_pub[65] || role?`; AUTH_CHALLENGE `sn[16] || server_pub[65]`;
  proofs `HMAC(secret, "conduit-v3-c2s"|"conduit-v3-s2c" || cn || sn || cpub || spub || role?)`;
  AUTH_OK or AUTH_ERR(code).
- `AuthErrorCode`: 1 BadVersion, 2 **BadProof** (keys differ -> Mac `ConnectionProblem::AuthRejected`),
  3 Malformed, 4 Paused. A phone with no stored credentials closes the socket without a reply.
- Optional role byte: Control 0 (absent = Control, byte-identical to pre-role v3), AdbBridge 1. Bound into both
  proofs; any other value is rejected.
- AEAD: HKDF-SHA256, salt `cn || sn`, IKM `session_key || ecdh_shared`, info `conduit-v3-aead-c2s` /
  `-s2c`; ChaCha20-Poly1305, nonce `[0;4] || counter_le` per direction, header as AAD. Every new TCP connection
  needs a new handshake (no session resumption); the pairing secret is long-lived.

### 6.3 RPC methods (55) and push topics (16)

- `sys.hello`, `sys.lan`, `sys.permissions`
- `notif.list`, `notif.reply`, `notif.action`, `notif.dismiss`, `notif.clear`, `notif.open` (a tap on the alert; 409 where Android would
  drop it), `notif.picture` (the sender's picture, a PNG of 112 px, at most 96 KiB; 404 without one)
- `vfs.list`, `vfs.stat`, `vfs.read`, `vfs.write_open`, `vfs.write_chunk`, `vfs.write_commit`,
  `vfs.write_abort`, `vfs.mkdir`, `vfs.rename`, `vfs.delete`, `vfs.storage_summary`, `media.query`,
  `media.thumb`, `vfs.search` (2026-12-06: bounded breadth-first name search under a root; reply has the
  `vfs.list` page layout, trailing bool = stopped early at 500 results / 1 MiB / 3 s / 250k entries; skips
  dot-entries unless the query starts with `.`, never follows symlinks, does not enter `Android/data`/`obb`;
  older phone apps answer 404 and the Mac falls back to the folder filter)
- `clip.set_text`, `clip.get_text`, `clip.set_image`, `clip.get_image`, `telemetry.get`, `media.control`,
  `call.control`, `ring.start`, `ring.stop`, `theme.get`, `theme.set`
- `player.get`, `player.command`, `player.icon`, `player.artwork` (2026-12-24, `CAP_PLAYER`: position, seek, speed, rating, volume,
  the playing app's own buttons and a picture of up to 1024 px; layout in `conduit-protocol/src/player.rs`; 409 when another
  app plays by now; older phone apps answer 404 and the Mac keeps previous / play / next)
- `apps.list`, `apps.icons`, `camera.sensors`, `camera.watch_orientation`, `camera.torch` (2026-12-06: action
  u8 off/on/query -> `available bool | on bool`; `CameraManager.setTorchMode` on the back lens with a flash; 409
  while a camera app holds the lens, 503 without a flash; the phone turns it off when the owning session ends)
- `handoff.set_screenshot_watch`, `handoff.read_shared`, `handoff.release_shared`, `handoff.open_url`,
  `handoff.open_file`
- `media.camera_start`, `media.camera_update`, `media.camera_stop`, `media.mirror_start`, `media.mirror_stop`,
  `media.input`, `media.request_keyframe`
- `adb.bridge.set_enabled`, `adb.bridge.arm`, `adb.bridge.disarm`

Push topics: `notif.added`, `notif.updated`, `notif.removed`, `notif.listener`, `telemetry.battery`,
`telemetry.media`, `telemetry.player` (right after it, on a change only), `telemetry.call`, `telemetry.ring`,
`telemetry.theme`, `camera.orientation`,
`handoff.screenshot`, `handoff.share`, `media.state`, `adb.bridge.state`. Pushes carry no sequence numbers; each
feed de-duplicates on its own (notification signatures, clipboard digests).

### 6.4 Phone listener, `swapSession` and `LanAccessGuard`

- Port **27777**. `lanEnabled = isWirelessEnabled && peerId not blank` -> `bind(*:27777, backlog 8)`; otherwise
  `bind(127.0.0.1:27777, backlog 2)` and non-loopback peers are closed at once. Bind failures retry every 1 s
  (no backoff). NSD is synced only after a successful bind.
- Pre-auth read timeout 3 s, post-auth 15 s. Thread per connection (`conduit-session`), one RPC worker per
  Control session (queue 64); the reader answers PING inline; writes use a fair `ReentrantLock`.
- **`swapSession`** (`CompanionService.kt` ~673): when a new **Control** session authenticates it replaces
  `currentSession` and closes the previous one. A USB handshake therefore retires a live Wi-Fi session (and its
  staged uploads: `CompanionSession.close()` -> `vfs.close()` discards unfinished `write_open`s). Bridge sessions
  never call it (max 2; a third evicts the oldest). Consequence for any second client (e.g. `rtt_probe`): it
  takes the phone's control session away from Conduit.app.
- **`LanAccessGuard`**: allowed sources loopback, 10/8, 172.16/12, 192.168/16, 169.254/16, fc00::/7, fe80::/10,
  v4-mapped. Max 2 concurrent unauthenticated LAN sockets (loopback never throttled). **5 failed logins -> 30 s
  lockout**, doubling per extra failure up to 15 min, 256 tracked IPs. **A successful authenticated LAN login
  clears that IP's record**; `clear()` on credential change and unpair; a service restart resets it. A TCP
  connect that is accepted and then closed before auth counts as a failure (hence `rtt_probe` caps raw probes at
  3 between successful Wi-Fi logins). Refused/unanswered connects never reach the app.

### 6.5 `adb forward` behaviour and the USB path

- `adb forward tcp:27777 tcp:27777` makes the **Mac's adb server** listen on `127.0.0.1:27777`. When nothing
  listens on the phone, the local connect still **succeeds** (1 ms) and the socket gets **EOF on the first read**
  (~9 ms). Measured on the V2437 with an unused port. It is never `ECONNREFUSED` unless the forward itself is
  missing. Any "is the companion up?" logic must treat early EOF/reset before AUTH_CHALLENGE as "not listening".
- `StartingService` (state query + `am start-foreground-service`) costs **1.83-1.92 s** on every USB connect
  (Phase 0). Dial + handshake over USB ~41 ms; over Wi-Fi 46 ms.
- Unplug detection today comes from reader EOF (instant on this hardware), else the 10 s heartbeat (worst case
  ~15 s), else the 10 s write timeout. There is no USB hot-plug watcher in Rust; Swift polls `adb devices -l` every
  10 s only while on Wi-Fi (for scrcpy routing, not for the tunnel).

### 6.6 `sys.lan` host selection (`NetworkAddressHelper.kt`, `LanStatusCodec.kt`, `CompanionService.lanStatusBody`)

- Hosts are reported only while the LAN listener is up. Interfaces must be up, non-loopback; names starting with
  `rmnet`, `ccmni`, `tun`, `tap`, `ppp`, `dummy`, `v4-` (CLAT), `clat`, `ipsec`, `lo` are always excluded.
- USB tethering interfaces `rndis`, `usb`, `ncm` are excluded from `sys.lan` (they vanish on unplug).
- Ranking: preferred interfaces `ap` (hotspot, e.g. `ap0`), `swlan`, `softap`, `wlan` with RFC 1918 first, then
  other RFC 1918, then preferred link-local, then the rest. Max 4 hosts, IPv4 only, RFC 1918 / 169.254 only.
- On the V2437 the Mobile Hotspot is **`ap0`** (10.20.30.175 in CP4-8, where there was no `wlan0`); shared
  Wi-Fi is `wlan0`. The Mac validates every reported host again (`is_allowed_lan_ip`), and every candidate must
  still pass the paired handshake.

### 6.7 Paired-phone-only ADB (Arduino-safe) and Shizuku

- Rule: see `CLAUDE.md` rule 2. Candidate filter = state `device`, `usb:` and `model:` present, not `host:port`,
  not `127.0.0.1:` bridge, not `._adb-tls-connect._tcp`, valid serial characters; selection = pinned serial or
  the single candidate where `pm path com.conduit.companion` succeeds.
- Current code: `hooks.rs::android_usb_serials` (requires `model:`) and `resolve_phone_serial` (uses `pm path`
  only when several candidates exist; with one candidate it returns it unverified). Swift
  `AdbDeviceList.androidUsbSerials` (requires `model:`); `TunnelModel.probePhoneSerial` takes `.first`;
  `AdbTarget.selector` / `streamingSelector` return `[]` when unknown, so `PairingController.runAdb` (line ~344)
  and `PhoneAppLauncher` (line ~39) can run plain `adb`. Fixes are in plan Tasks 2/5/6 (section 10).
- The probes already comply (`resolve_phone_serial` in `rtt_probe.rs`, `serial()` in `perf-baseline.sh`); an argv
  trace through a logging wrapper (`CONDUIT_ADB`) showed 27 calls: 23 with `-s <phone>`, 4 host-only
  `devices -l`, 0 naming the Arduino.
- Shizuku needs adbd on 5555 (user's Termux script). Conduit never uses 5555; Wireless scrcpy arming replaces
  it with a random high port, so remind the user to run `adb -s <phone> tcpip 5555` afterwards.
- The bridge's local listener skips ports adb and scrcpy own: 5037, 5554-5585, 27183-27199.

### 6.8 OriginOS 6 quirks (from `V2437-OriginOS6.md`)

- No `android.software.freeform_window_management`; freeform exists only via `enable_freeform_support=1`. Per-
  display freeform works with that flag alone (`set-display-windowing-mode -d <id> 5`).
- With `force_desktop_mode_on_external_displays=1` (this phone's setting) every public virtual display gets
  decorations and vivo's `SecondaryDisplayLauncher` crash-loops on many sizes, taking phone gesture navigation down
  (CP2-1/2). PC Mode therefore runs `--no-vd-system-decorations` with the forced-desktop flag off for the session.
- That flag also makes App Window displays freeform (P2c); fixed per display with mode 1 (G2c).
- vivo's secondary home draws nothing; `keyevent 3` on a virtual display shows it and hides everything. Use the
  Conduit desktop as home; Back = `input -d <id> keyevent 4`.
- A standard fullscreen task on a freeform display gets a lavender maximized caption bar (CP3-1); the desktop is
  started as a home task to avoid it.
- Launching an app that is open elsewhere moves its task (P2b reuse): App Window -> PC Mode steals it, and the
  Apps tab Phone button (`monkey`) brings it to the front on the App Window display instead of the phone.
- `cmd display power-on` does not exist on Android 16; use `power-reset 0`. `power-off 0` sent within ~5 s of a
  `power-reset 0`, or right after a display closes, does not hold.
- H.265 fails at 3456x2234 (alignment); the planner aligns to 16 px. Encoder limit 3840x2160.
- `show_ime_with_hard_keyboard=0` has no effect on scrcpy displays; the soft keyboard shows anyway (K6/K7).
- `--display-ime-policy=hide` loses typed text (K3); use `local`.
- OriginOS shifts a freeform window ~120 px when an intent brings it forward; every raise re-sends bounds.
- Some apps draw their caption white on white (Airtel); Conduit's own window controls cover them.
- Hotspot: no shell command starts a soft AP (`cmd tethering` unimplemented). Turning the phone's Wi-Fi client
  on may stop the hotspot (unverified, so treated as dangerous).
- The bundled scrcpy prints harmless `Could not open icon image` / `Could not load icon` / `Could not load
  disconnected icon` lines; `ScrcpyLog` ignores them.
- Pre-existing vivo multi-window settings (`mini_freeform_*`, `com.vivo.smartmultiwindow.*`) did not interfere.

---

## 7. Bug and known-issues register

### 7.1 TOP PRIORITY: broken notifications on the V2437 (Android 16 / OriginOS 6)

User-reported symptoms (user-provided):
- **(A)** stale or old notifications appear on the Mac and stay out of sync with the phone's notification shade;
- **(B)** messaging apps (WhatsApp, Telegram, Instagram) do not show their messages on the Mac.

**Status 2026-12-06:** diagnosed on the V2437 and fixed; device results in
`scripts/probes/results/V2437-OriginOS6.md` ("Notifications diagnosis and fixes", N1-N5). B-1 (WhatsApp redacted)
fixed in `66ce123`; Telegram/Instagram were blocked by phone settings, not Conduit. Stale Alerts (A-2/A-3), quiet
rows (A-4, wire flag bit 3 `silent`) and the `MainActivity` `RejectedExecutionException` crash fixed in the
working tree. A-1 (OriginOS unbinding the listener) was not observed. Still open: earlier `MessagingStyle` messages
do not reach the Mac (B-2), rebind after `onListenerDisconnected`, `Notification.when` (A-5).
The trace below is the original 2026-12-05 read-only analysis.

**Pipeline, end to end**

1. **Manifest** (`android/app/src/main/AndroidManifest.xml` 163-171): `NotificationRelayService`,
   `BIND_NOTIFICATION_LISTENER_SERVICE`, intent filter `android.service.notification.NotificationListenerService`,
   **no** `default_filter_types` / `disabled_filter_types` meta-data. `POST_NOTIFICATIONS` declared (line 18).
2. **Listener** (`android/app/src/main/java/com/conduit/companion/NotificationRelayService.kt`):
   - `activeKeys` in-memory set (26). `onListenerConnected` (29-35) clears and re-seeds it from
     `activeNotifications`, sets `bound`, dispatches `ListenerState(true)`. `onListenerDisconnected` (37-42) clears
     it and dispatches `ListenerState(false)`.
   - `onNotificationPosted` (50-60): non-relayable -> `Removed` only if the key was known; else `Added` if new key,
     `Updated` otherwise. `onNotificationRemoved` (62-65): 1-arg overload only, `Removed` only if known. No
     `onNotificationRankingUpdate`, no `RankingMap` use.
   - Filter `NotificationFilter.shouldRelay` (`NotificationModel.kt` 89-95): drops group summaries
     (`FLAG_GROUP_SUMMARY = 0x200`, line 90), everything of Conduit's own, and empty/oversized keys. Other apps'
     ongoing / foreground-service / media rows are relayed (flagged).
   - Text (`toRecord`, lines 76-77): `EXTRA_TITLE_BIG ?: EXTRA_TITLE` and `EXTRA_BIG_TEXT ?: EXTRA_TEXT` only.
     **No `MessagingStyle` / `EXTRA_MESSAGES` / `EXTRA_TEXT_LINES` / `EXTRA_CONVERSATION_TITLE` /
     `EXTRA_SUMMARY_TEXT` / `InboxStyle` handling.** Time = `sbn.postTime`, not `Notification.when`.
   - Sensitivity (`NotificationModel.kt` 102-103): `visibility == VISIBILITY_SECRET || (visibility ==
     VISIBILITY_PRIVATE && hasPublicVersion)`. `VISIBILITY_PRIVATE` (0) is Android's default.
   - `snapshot()` (111-122): relayable rows sorted by `postTime` desc, capped at `MAX_LIST_LEN` 256; returns
     `(bound, [])` on `SecurityException` or null. `RelayBackend.svc()` (209) returns null while unbound, so
     `notif.list` answers `(false, [])`.
   - Rebind: `requestRebindIfNeeded` (199-203) only from `CompanionService.onStartCommand` (~259) and
     `MainActivity.onResume` (~126). Nothing rebinds after `onListenerDisconnected`.
   - Push: single-thread executor -> `CompanionService.pushNotification` (~940) ->
     `currentSession?.pushNotification(event) ?: false`. With no session the event is dropped (but `activeKeys`
     already changed).
3. **Protocol** (`crates/conduit-protocol/src/notif.rs`): record = key, package, app_label, id, tag,
   post_time_ms, is_ongoing, is_sensitive, is_media, title (≤1024), text (≤4096), actions (≤16); list ≤256;
   golden `testdata/notification_record.hex`.
4. **Rust tracker/feed** (`crates/conduit-transport/src/notifications/`):
   - `tracker.rs`: signature `package|id|tag` (key, user and time ignored), LRU 1024. `begin_session` unprimes.
     `apply_snapshot` ignores unbound snapshots; otherwise replaces signatures and primes. Toast only when primed,
     not ongoing, not media, and either `Added` of a new signature or a title+text fingerprint change (79-84).
     `Updated` for an unseen signature is silent. `ListenerState` unprimes.
   - `feed.rs`: resync on every Active, on `ListenerState{bound:true}` and on broadcast lag (channel 256).
     **`if let Ok(snap) = handle.notif_list().await` (line 25): a failed resync is ignored, never retried, and
     nothing is sent to Swift.** On disconnect it only unprimes.
   - `sensitive.rs` 63-74: redacted when `record.is_sensitive` or (Hide Sensitive Apps and a banking/wallet/
     authenticator/password-manager package). Messaging apps are not in that list.
5. **FFI** (`crates/conduit-ffi/src/lib.rs`): `NotificationItem` (197-209: key, package, app_label,
   post_time_ms, is_ongoing, is_sensitive, redacted, title, text, otp, actions; id/tag/is_media dropped),
   `NotificationEvent` Toast/Changed/Removed{key}/Synced/ListenerChanged (251-259),
   `subscribe_notifications` (545-564), `list_notifications` (567-570).
6. **macOS**: `macos/Conduit/NotificationStore.swift` keeps `active: [String: NotificationItem]` keyed by
   `sbn.key` (memory only). Toast/Changed upsert (83-87), Removed deletes + dismisses the toast (88-90), **Synced
   replaces the dictionary only when the listener is bound (91-97); ListenerChanged only sets `listenerBound`
   (98-100); nothing clears `active` on disconnect.** `UI/AlertsView.swift` sorts by `postTimeMs` (11-16) and
   renders `active` whatever the tunnel state (146-170); redacted rows show "Hidden for privacy" (225-230).
   `UI/HomeView.swift` recent alerts (666-690, `sortedAlerts` 877-882) and
   `UI/PcMode/NotificationsPopoverView.swift` read the same store. Toasts: `FloatingToastController.swift`
   (max 4, updated in place by key). **`UNUserNotificationCenter` is not used anywhere** in `macos/` (by rule).

**Ranked causes**

Bug A (stale rows):
1. CONFIRMED BY CODE: while the phone listener is unbound, the Mac list freezes (Synced with
   `listenerBound=false` and `ListenerChanged(false)` leave `active`; the phone sends nothing and has no rebind
   after `onListenerDisconnected`). OriginOS unbinding/killing the listener would produce exactly this
   (hypothesis to confirm on device).
2. CONFIRMED BY CODE: rows survive disconnects. Removals that happen while the Mac is offline stay until a
   successful bound resync.
3. CONFIRMED BY CODE: a failed `notif.list` is never retried (`feed.rs:25`), leaving rows stale and the tracker
   unprimed (every later event silent).
4. CONFIRMED that ranking is ignored / HYPOTHESIS that it explains A: the Mac shows ongoing, silent,
   minimised or OEM-folded rows the OriginOS shade hides.
5. CONFIRMED BY CODE: the Mac sorts and shows `postTime`, not `Notification.when` (what the shade shows).
6. HYPOTHESIS (low): vivo App Clone (user 999): the tracker signature drops the user id.
7. REFUTED: "Synced merges instead of replacing", "Mac keyed by `package|id|tag`".

Bug B (messaging apps):
1. CONFIRMED rule / HYPOTHESIS trigger: `VISIBILITY_PRIVATE` + `publicVersion` (common for messaging apps) marks
   the row sensitive, and phone-marked sensitive is **always** redacted -> "Hidden for privacy", even with Hide
   Sensitive Apps off.
2. CONFIRMED BY CODE: no `MessagingStyle` extraction; content in `EXTRA_MESSAGES` / `EXTRA_TEXT_LINES` never
   reaches the Mac (body empty or a generic "N new messages").
3. CONFIRMED rule / HYPOTHESIS trigger: a new message that changes only `EXTRA_MESSAGES` keeps the same
   title+text fingerprint, so it never toasts.
4. HYPOTHESIS: content only in a group summary (always dropped) with no relayable child.
5. CONFIRMED BY CODE: unprimed tracker = silent (see A-3); an empty bound snapshot primes nothing useful.
6. HYPOTHESIS: Settings > Notification read, reply & control > Conduit excludes "Conversations" or specific apps
   (no listener filter meta-data is declared, but the user/OEM can narrow it).
7. HYPOTHESIS (low): Android 15+ OTP redaction for untrusted listeners.

**Read-only diagnostics (always `adb -s <phone serial>`; never print notification text; never `--noredact`)**

```sh
P=$CONDUIT_PHONE_SERIAL
adb -s $P shell settings get secure enabled_notification_listeners
adb -s $P shell dumpsys activity services com.conduit.companion | grep -E "ServiceRecord|NotificationRelayService|app=|createTime|restartCount|crashCount|bindings"
adb -s $P shell dumpsys activity exit-info com.conduit.companion | grep -E "timestamp|reason|description|importance" | head -40
adb -s $P shell am get-standby-bucket com.conduit.companion
adb -s $P shell cmd appops get com.conduit.companion RUN_ANY_IN_BACKGROUND
adb -s $P shell cmd notification list | awk -F'|' '{print $2}' | sort | uniq -c      # live rows per package only
```

For per-row flags of the three messaging apps, filter `dumpsys notification` down to the `NotificationRecord(`
header (pkg, flags, `vis=`, `publicVersion`, `groupKey`) and extra **key names and lengths only**, masking `tag=`
and `key=`. Test the filter with `| head` first and confirm no free text passes. Look for flag bit 0x200 (group
summary, B-4), `vis=PRIVATE` + `publicVersion` (B-1), `android.template=...MessagingStyle` and `android.messages`
present with `android.text` missing/short (B-2). Mac-side check: go offline, clear a phone notification, reconnect;
if it stays in Alerts, the resync failed (A-3).

**Fix direction (proposal; not approved or implemented)**
- Phone: extract `MessagingStyle` (conversation title, last N `sender: text` messages), `EXTRA_TEXT_LINES` and
  summary text through a pure, JVM-testable function over the extras; use `Notification.when`; reconsider the
  `PRIVATE + publicVersion` sensitivity rule (honour the user's lock-screen setting instead of always redacting);
  call `requestRebind` after `onListenerDisconnected` with backoff; consider a summary row when no child is
  relayable; optionally consult `RankingMap` to hide what the shade hides.
- Rust: retry a failed resync with backoff and emit a "stale" event; fold message count / `when` into the
  fingerprint so new messages toast.
- Mac: mark or clear `active` on disconnect and on `ListenerChanged(false)`; show a "not live" state in Alerts;
  add `NotificationStore` tests (none exist today).
- Tests: Kotlin fixtures for MessagingStyle / InboxStyle / group summaries / public versions; Rust tracker
  tests for failed resync and fingerprint changes. Every test and log must stay content-free.

### 7.2 Deferred Checkpoint 4 open issues

1. **Closing an App Window can undo the Mirror-only "Toggle Phone Screen Off".** With an App Window as the only
   virtual display, closing it turned display 0 back on in 1 of 2 rounds; `power-off 0` within ~5 s of a
   `power-reset 0` or right after a display closes does not hold (CP4-6). PC Mode's Keep Phone Screen Off is not
   affected (a PC Mode display keeps running).
2. **App Windows vs PC Mode and the Phone button (task stealing).** Launching an app on the PC Mode display while
   it is in an App Window moves its task to PC Mode and the App Window shows vivo's blank home; the Apps tab Phone
   button (`monkey`) brings the task forward on the App Window display instead of the phone screen (P2b reuse,
   CP4-5).
3. Not checked: which window plays audio when an App Window opens while Mirror runs.

### 7.3 Phase 0 unresolved Wi-Fi anomalies

- **1 GiB Wi-Fi upload dropped** with `upload: not connected` after ~427-431 s (session ended at probe time
  t=+704.7 s), Mac on the phone's hotspot, phone screen asleep. Idle Wi-Fi RTT p95 was 90.75 ms (power-save
  signature). Likely a ≥10 s stall hitting the Mac's 10 s per-frame write timeout or 10 s liveness timeout; uploads
  cannot resume. Root cause not proven.
- **Failover then looped**: `EnsuringForward` (~25 ms, NoPhone) -> `Connecting` -> `Reconnecting` ~130 ms later,
  never `Handshaking`, i.e. the TCP connect failed fast (refusal/unreachable, not the 2 s timeout), yet `nc` and a
  relaunched Conduit.app connected to 10.20.30.175:27777 shortly after. Hypotheses: phone listener rebinding
  after unplug (`acceptLoop` 1 s retries), OriginOS background network restriction while screen-off and unplugged,
  or (less likely) Local Network privacy for the Terminal-launched probe.
- The instrumented `perf-baseline.sh mini` (256 MiB Wi-Fi upload+download, 5 failover cycles: 3 screen on, 2
  screen off, errno-level TCP probes, phone state snapshots, bytes-at-failure) is built and verified but blocked by
  the pairing mismatch (section 8.3).

### 7.4 Other bugs, caveats and gaps found in the audit

| # | Issue | Where | Status |
|---|---|---|---|
| 1 | Auto mode never upgrades Wi-Fi -> USB on replug | `manager.rs` `active()` (`ModeChanged` only re-routes when the route is disallowed) | plan Phase 1 |
| 2 | Plain-`adb` fallback when no serial is known | `AdbTarget.selector` / `streamingSelector`, `PairingController.runAdb` (~344), `PhoneAppLauncher` (~39) | plan Task 6 |
| 3 | `resolve_phone_serial` returns a single `model:` candidate without `pm path`; Swift `probePhoneSerial` takes `.first` | `hooks.rs` ~97, `TunnelModel.swift` | plan Tasks 2/5/6 |
| 4 | API 29 All Files mismatch: UI says granted below Android 11 (`ui/CompanionStatus.kt:79`) while the backend denies (`AndroidVfsBackend.kt:383`) | Android | plan Task 15 |
| 5 | Keychain prompt on the first Release launch even with the "Conduit Local Dev" identity (`SecurityAgent` stayed up, no tunnel until answered); the app also reads the Keychain twice at launch, once synchronously on main (`TunnelModel.connect`) | `SessionSecretStore.swift`, `AppDelegate.connectIfPaired`, `TunnelModel.swift:110` | plan Tasks 7/13 |
| 6 | `MainActivity` lingers: with the UI alive the process held 76.5 MB Graphics, ~20 UI/GPU threads, and its 1 s status poller (`conduit-ui-status`) had 37.7 s CPU, >20x the RPC thread; 59 threads persisted after the activity was destroyed | `MainActivity.kt` (`REFRESH_MS` 1000), `ui/CompanionApp.kt` (hidden tabs stay composed), `PulseDot` 120 Hz | plan Task 15 + re-measure |
| 7 | Network callbacks rebind the server socket and re-register NSD even with Wireless Mode off; bind retries every 1 s with no backoff | `CompanionService.kt` 370-376, 618-674 | plan Task 7 |
| 8 | Notifications are built and dispatched with no Mac attached; no coalescing of progress updates | `NotificationRelayService.kt` 50-60 | plan Tasks 7/14 |
| 9 | `call.refresh()` emits a call push on every `onStartCommand`; `artwork()` never recycles the scaled bitmap | `TelemetryBridge.kt` | plan Task 7 |
| 10 | Whole-app SwiftUI invalidation from every `onChange` (latency ping every 15 s, battery, media, icon batches); `routeMedium` calls `SCNetworkInterfaceCopyAll` from view bodies; Settings re-filters 819 themes per pass | `AppDelegate.storeDidChange`, `TunnelModel.swift`, `ThemeStudioCard.swift` 286-296 | plan Tasks 7/11/12 |
| 11 | Closing the Workspace keeps the SwiftUI tree (`isReleasedWhenClosed = false`) and unbounded caches (`AppCatalogStore.icons`, `PixelThemeStore.paletteCache`) | macOS | plan Task 12 |
| 12 | Each AEAD frame allocates and copies 3-4 times on both sides; uploads, WebDAV PUT and share downloads are serial | `aead.rs`, `io.rs`, `transfer.rs`, `dav.rs`, `share.rs`; `AeadSession.kt` | plan Phases 2/4 |
| 13 | `CachingVfs.dirs` unbounded | `conduit-vfs/src/cache.rs` | plan Task 10 |
| 14 | `uniffi` `cli` feature compiled into the library | `crates/conduit-ffi/Cargo.toml` | plan Task 10 |
| 15 | Xcode project has no test targets; `test-all.sh` never runs `swift test` | `project.yml`, `scripts/test-all.sh` | open (run `swift test` manually) |
| 16 | `perf-baseline.sh` creates an empty `results/perf-<ts>/` folder on every invocation, including `route` / `phone` / usage errors (5 such folders exist) | `scripts/probes/perf-baseline.sh` (mkdir at top) | open, probe-only |
| 17 | Stale doc comment: numbered candidate list omits `sys.lan` | `macos/Conduit/Helpers/LanEndpointHelpers.swift` 85-92 | open |
| 18 | README is Slice 1-3.5 era (see section 1) | `README.md` | open |
| 19 | Untested live: unplug with the screen off over RNDIS; a real unplug's "Device disconnected" message for App Windows; `task resizeable` on a truly non-resizable app; hotspot Quick Settings guard pressed live (unit tests only); right-click forwarding beyond Brave/Firefox | `V2437-OriginOS6.md` | open |
| 20 | `build-scrcpy.sh` clones from GitHub at build time (the only network use; build-time, not runtime) | `scripts/build-scrcpy.sh` | accepted |
| 21 | `MediaQueue`/FFI listener callbacks run on the 2-thread `conduit-net` runtime; a slow Swift listener can tie up a worker (media uses its own thread) | `conduit-ffi` | considered, not planned |
| 22 | Phone dismissal reasons and `Notification.when` unused (see 7.1) | Android | with 7.1 |

---

## 8. Checkpoint history and exact current state

### 8.1 Commit history (`git log`, oldest first)

| Commit | Date | Subject |
|---|---|---|
| `111bd2e` | 2026-11-29 | Slice 1: binary protocol, persistent tunnel, UniFFI bridge, companion skeleton |
| `596773f` | 2026-11-29 | Slice 2: verified notification push pipeline, Rust tracker, floating toasts |
| `ed1f710` | 2026-11-29 | Slice 3: zero-copy VFS, MediaStore, loopback WebDAV Class 2 mount |
| `1cac460` | 2026-11-29 | Slice 3.5: NetFS Basic Auth mount at /Volumes, fix 90s webdavfs quota deadlock |
| `5bcd194` | 2026-11-29 | Slice 4: Super Clipboard, live telemetry, media/call/ring controls |
| `7c6e023` | 2026-11-29 | Slice 4.5: automated duplex clipboard sync via UID 2000 watcher and echo guard |
| `37e17dd` | 2026-11-30 | Slice 5: app catalog, upright camera preview, and scrcpy sessions |
| `2e74ef6` | 2026-11-30 | Checkpoint: Slice 6 baseline + Antigravity fixes (`master` tip) |
| `925730a` | 2026-12-01 | Slice 7.1-7.2: instant screenshot and photo handoff |
| `11bfbbe` | 2026-12-02 | Slice 7.3: mandatory post-auth ChaCha20-Poly1305 AEAD wire encryption |
| `20baa20` | 2026-12-02 | Slice 7.4: Protocol v3 P-256 PFS handshake, out-of-band pairing, and Keychain/Keystore storage |
| `e23cf82` | 2026-12-02 | Slice 7.5: hotspot-ready encrypted Wi-Fi tunnel, QR pairing, and Camera2 fix |
| `328ae19`, `fc0ab47` | 2026-12-02 | UI: PixelOS Material 3 Expressive workspace checkpoint (x2) |
| `d10a561` | 2026-12-03 | Slice 7.6: wireless camera/mirror, share handoff, and connectivity fixes |
| `b892ce6` | 2026-12-03 | Android: PixelOS companion UI, Match Mac theme, smooth 120 Hz motion |
| `66b3e15` | 2026-12-03 | Android: fix Send clipboard crash; Disconnect and Conduit off now stick |
| `bacabf0` | 2026-12-03 | Slice 8.1: session roles and lossless streams for the encrypted ADB bridge |
| `8b7854d` | 2026-12-03 | Slice 8.2: Android ADB bridge service, bridge control calls, and hello capabilities (cargo 295, gradle 265/variant) |
| `bd2a86e` | 2026-12-03 | Slice 8.3: Wireless scrcpy on macOS over the encrypted ADB bridge, signed launches (cargo 307, gradle 265) |
| `5c2cf9d` | 2026-12-03 | Slice 8.4: cable-free clipboard sync, phone kill switch, and reboot-aware re-arming (cargo 316, gradle 270) |
| `b8ad067` | 2026-12-03 | Stop tracking android/hidden-stubs build output (gradle 270/variant) |
| `2425d71` | 2026-12-03 | Task 1: PC Mode / App Windows probes on V2437 (Android 16 / OriginOS 6) |
| `f133b4a` | 2026-12-04 | Checkpoint 3: DeX-grade PC Mode desktop, taskbar, tiling and Quick Settings (Tasks 2-11; carries the uncommitted Checkpoint 2; swift 143, gradle 299) |
| `d3fc725` | 2026-12-04 | Feature 1: Keyboard Shortcuts system, in-place Settings editor and keyboard navigation |
| `2fb0bde` | 2026-12-04 | Feature 2: Phone Camera Recording with graceful finalization, recording panel and shortcut |
| `a226d77` | 2026-12-04 | **Checkpoint 4**: App Windows parity (Task 12), cross-mode coexistence (Task 13), hotspot `sys.lan` fix, Wi-Fi bridge verification (Task 14) |

The PC Mode plan's tasks are numbered separately from the optimization plan in section 10: PC Mode Task 1 =
probes, Tasks 2-11 = Checkpoints 2-3, Tasks 12-14 = Checkpoint 4.

### 8.2 Verified state at `a226d77` (2026-12-05, this audit)

| Gate | Command | Result |
|---|---|---|
| Rust | `cargo test --workspace` | **325 passed**, 0 failed, 27 test binaries (unit, integration, doc-tests) |
| Probe | `cargo test -p conduit-ffi --example rtt_probe` | 4 passed (not part of `--workspace`) |
| Swift | `swift test --package-path macos` | **268 passed**: 191 Swift Testing in 36 suites + 77 XCTest (ConduitScrcpyTests 50, ConduitHelpersTests 27) |
| Android | `./gradlew test` | **306 passed per variant** (debug, release, optimized), 0 failures |
| Release app | `bash scripts/run-macos.sh --release` (2026-12-04) | built, signed "Conduit Local Dev", launched |
| Optimized APK | `./gradlew assembleOptimized` + `adb -s <phone> install -r` (2026-12-04) | installed over debug, pairing kept |

### 8.3 Working tree and pairing state

Uncommitted (all Phase 0 probe work; no app source changed since `a226d77`):
- `crates/conduit-ffi/examples/rtt_probe.rs` (new, 1503 lines)
- `scripts/probes/perf-baseline.sh` (new)
- `docs/perf/baseline-2026-12-05.md` (new)
- `scripts/probes/results/perf-20261205-{042108,042502,052258,065628,123751,123842,123906,131432,152658}/`
  (only `052258` and `123906` hold real data; the rest are empty or aborted)
- This audit added `CLAUDE.md`, `AGENTS.md`, `docs/HANDOFF.md` and the `.gitignore` line for the git-ignored
  `CLAUDE.local.md`.

**Pairing is broken (2026-12-05).** `rtt_probe --auth-check` gets `AuthErr` 2 `BadProof` from the V2437, and
Conduit.app logs `connection problem: authRejected`. The Mac's Keychain item was rewritten at 2026-12-05 11:00:44
IST by a pairing (Bonjour browser restart 14 ms later) and now holds a peer id whose advert resolves to a different
Android device on the network; the V2437 still advertises the peer id it had on 2026-12-04 (CP4-8). Details and the
exact identifiers are in `CLAUDE.local.md` and `docs/perf/baseline-2026-12-05.md`. Fix: re-pair the V2437 via QR,
then `rtt_probe --pairing-check` (expect `verdict=match`) and `--auth-check` (expect `outcome=accepted`).

---

## 9. Phase 0 baselines (Release builds; full tables in `docs/perf/baseline-2026-12-05.md`)

Setup: Apple M4 / 16 GB Mac; V2437 on Android 16 / OriginOS 6; commit `a226d77`; Release app with universal
release FFI; `optimized` APK. Raw data: `scripts/probes/results/perf-20261205-052258/` and `-123906/`.

**Sizes**

| Item | Value |
|---|---|
| `Conduit.app` (Release) | 34.3 MiB; main binary 18.4 MiB; no debug dylibs |
| `macos/Libs/libconduit_ffi.a` | 183.8 MiB universal release (was a 315 MB arm64 **debug** build before Phase 0) |
| `libconduit_ffi.a` per arch / `.dylib` per arch | 91.8 / 92.0 MiB; 3.2 MiB |
| APK `optimized` / `debug` | 4.8 MiB (5,035,332 B) / 33.7 MiB. Inside the optimized APK: `classes.dex` 3.25 MB, `resources.arsc` 1.10 MB, two fonts 0.33 MB, `libandroidx.graphics.path.so` ~10 KB per ABI |

**macOS app, one process (pid 64880), 60 s settle + 6 x 5 s samples**

| Scenario | Footprint (peak) | RSS | CPU | Idle wakeups/s | Threads |
|---|---|---|---|---|---|
| A USB, Workspace closed, fresh | 35.2 MB (60.3) | 116.9 MiB | 0.07% | 2.3 | 10 |
| B USB, Home | 78.5 MB (136.4) | 180.8 MiB | 0.75% | 2.2 | 11 |
| C USB, Apps | 86.6 MB (146.2) | 190.9 MiB | 0.42% | 2.6 | 10 |
| D USB, Files | 108.6 MB (177.4) | 218.7 MiB | 0.43% | 2.1 | 9 |
| E USB, Settings | 148.2 MB (233.1) | 278.5 MiB | 2.13% | 5.0 | 10 |
| F USB, PC Mode | 124.0 MB (233.1) | 284.5 MiB | 0.78% | 3.5 | 10 |
| G Wi-Fi, Workspace closed (after A-F) | 117.2 MB (233.1) | 287.8 MiB | 0.32% | 2.4 | 10 |

Findings: Settings is the most expensive screen because every invalidation re-filters 819 themes, re-reads
`routeBadge` (`SCNetworkInterfaceCopyAll`) and `peerDescription` (sync FFI), and commits many layers (CoreAnimation
176 KB -> 8.4 MB). PC Mode's streaming cost is in `scrcpy-conduit`, which was not sampled. At G, 55 MB of the 88 MB
`Malloc Small` is reclaimable; about 17 MB over a fresh launch is genuinely retained (hosting tree + caches).
Replug at G: the app stayed on Wi-Fi for 60 s (expected).

**Android companion**

| State | Total PSS | Graphics | Native | Java | CPU | Threads |
|---|---|---|---|---|---|---|
| UI-inflated (`MainActivity` alive, screen asleep, Mac on USB) | 151,328 KB (147.8 MiB) | 76,508 KB | 22,972 KB | 8,940 KB | 0.967% (58 ticks/60 s) | 52 |
| Service-only (activity destroyed, screen off, no Mac session: pairing broken) | 67.9 MiB | 0.5 MiB | 10.3 MiB | 7.2 MiB | 0.367% (11 ticks/30 s) | 59 |
| Reference (2026-12-04 dry run: no Mac, no UI) | 13.0 MiB | 0 | 0.8 MiB | 0.4 MiB | 0 ticks/10 s | 17 |

UI-inflated also: RSS 168 MB (high-water mark 458 MB, lifetime), Code 6,488 KB, 0 held wake locks, 0 alarms,
0 jobs, `CompanionService` foreground `connectedDevice`. Frame stats were invalid (screen asleep). A cold UI
launch earlier: 15 frames, 20% janky, p50 93 ms. Still needed: service-only **with** a live Mac session.

**Transport (`rtt_probe`, Conduit.app quit)**

| Metric | Value |
|---|---|
| Cold connect to Active (USB) | 1911 ms, of which 1833 ms `StartingService`; dial + handshake 41 ms |
| USB reconnect | 1938 ms (1918 ms `StartingService`) |
| Mode switch to Wi-Fi (Disconnected -> Active) | 46 ms |
| Ping idle, USB | p50 5.27 / p95 7.12 / max 20.27 ms |
| Ping idle, Wi-Fi (phone hotspot) | p50 11.48 / p95 90.75 / max 96.99 ms |
| 1 GiB upload, USB | 106.6 s, 9.61 MiB/s; ping p50 10.12 / p95 23.11 / max 77.55 ms |
| 1 GiB download, USB | 40.0 s, 25.58 MiB/s; ping p50 24.52 / p95 39.35 / max 42.80 ms |
| Verify | byte-identical |
| 1 GiB upload / download, Wi-Fi | ABORTED (7.3) / not run |
| Unplug detection | 0 ms (reader EOF at the same instant adb saw the device go) |
| Unplug -> Wi-Fi Active | never reached (ABORTED, 7.3) |
| Replug -> USB | INVALID as a baseline (promotion happened only because Wi-Fi kept failing) |

Upload vs download: ~26 ms per 256 KiB chunk with one chunk in flight -> pipelining (Task 9) is the main upload win.

---

## 10. Approved optimization and USB Auto-Upgrade plan

Approved by the user on 2026-12-05. Execute one phase per clean, verified commit, after the notification fixes
(section 12). Phase 0 (Task 1) is done except the mini pass. Every phase must pass the four gates and be re-measured
with the probes on Release builds.

### 10.1 Locked decisions

1. **`SDL_MAC_BACKGROUND_APP`**: keep `ScrcpySessionManager` removing it; update the workspace rule to match
   (done in `CLAUDE.md` / `AGENTS.md`; `.kiro/steering/swift.md` still says `=1`, see section 13).
2. **Defer the USB upgrade while busy**: never interrupt active bridge streams (PC Mode, App Windows, Mirror over
   the bridge), wireless H.264, or transfers.
3. **"Conduit Local Dev" certificate script**: add a one-time, offline script that creates the self-signed
   identity in the login Keychain (Task 13). An identity with that name already exists on this Mac.

### 10.2 Amendments (all approved)

- **A1, Task 5 busy gate:** an explicit `active_transfers` refcount (RAII `TransferGuard`) held from transfer
  start through final commit/rename for VFS uploads and downloads (`conduit-vfs/src/transfer.rs`, including
  `.conduit-part` rename and `sync_all`), share transfers (`conduit-ffi/src/share.rs`), WebDAV PUT (first body
  read through `write_commit`, `dav.rs` 548-610) and WebDAV GET. `pending.is_empty()` alone can be true between
  chunks and let `swapSession` discard a staged upload.
- **A2, Task 12 workspace teardown:** keep the last section and search state in a long-lived model
  (`WorkspaceCommands` / `AppEnvironment`); after releasing the `NSHostingController`, verify ⌘1-⌘6, ⌘, and ⌘F
  land on the right section / focus the search field, and a plain reopen restores the last section.
- **A3, Task 13 `ScrcpyRouteTuning`:** keep the 8 Mbit/s cap and ≥50 ms video buffer on all bridge streams (a
  Mirror picture the user chose: 16 Mbit/s and its own size since 2026-12-25; it was 8 and 1600 px); never shrink PC Mode's virtual display geometry or cap Camera Recording
  resolution.
- **A4, Task 16 font subsetting:** the subsetter must find icon references in Kotlin automatically (or read one
  shared icon list) and fail if a referenced icon is missing.
- **A5, Task 5 preflight (corrected 2026-12-05):** on a Wi-Fi -> USB upgrade run `ensure_forward`
  (`adb -s <phone> forward tcp:27777 tcp:27777`), **skip `start_service`** and dial `127.0.0.1:27777` directly
  (the live Wi-Fi session proves the service runs and already passed the Off/Paused check). Fall back to
  `start_service` + one more dial **only on EOF/reset before AUTH_CHALLENGE** (what `adb forward` does when nothing
  listens) **or a local `ECONNREFUSED`** (forward missing). `AuthErr` (BadProof/Paused), timeouts and post-challenge
  failures keep Wi-Fi with upgrade backoff. Cold connects keep `start_service`. Keeps replug ≤3 s (1.5 s debounce
  + ~0.1 s).
- **A6, Tasks 2/5/6 paired-phone-only ADB:** presence and every hook use one resolved serial (section 6.7).
  `usb_watch.rs` reports only that serial (`adb -s <s> wait-for-usb-device` / `wait-for-usb-disconnect`, or
  `track-devices -l` filtered to it); re-resolve with `pm path` only when a new `model:` candidate appears;
  `hooks.rs` caches the serial for the session; `AdbTarget.shared.serial` comes from the Rust watcher via
  `subscribe_usb_presence`; callers skip adb ("phone not on USB") instead of running plain `adb` when no serial is
  known. Tests use a V2437 + Arduino fixture in `hooks.rs`, `usb_watch.rs` and `AdbDeviceListTests`.

### 10.3 Corrections found in this audit (apply when executing)

- **Task 13 is partly implemented already.** `ScrcpyConfig.tunedForBridge()` (ScrcpyConfig.swift ~452-467,
  called from `ScrcpySessionManager.swift` 298-299 for bridge serials) applies `ScrcpyWifiTuning.bridge`
  (`--keyboard=uhid --video-buffer=50 --audio-buffer=150`; 80 until 2026-12-25), switches an untouched Balanced **Mirror** to the
  `wifi` preset (1600 px, 6 Mbit/s), and caps **PC Mode** at `ScrcpyDesktopOptions.bridgeBitRate` = 8 Mbit/s
  (tested: `testBridgePcModeKeepsOneKeyboardAndCapsBitRate`). PC Mode's `--video-buffer` is `max(100, tuning)`.
  An earlier plan note said the cap existed only in a comment; that was wrong. Remaining gap for A3: user-picked
  Mirror bit rates and Camera on the bridge are not capped at 8 Mbit/s. Re-audit before writing new code.
- **Task 16's font is already subset.** `scripts/build-android-symbols.py` subsets
  `material_symbols_rounded.ttf` (152,960 B) from a hard-coded 69-name `ICONS` list and generates
  `PixelIconCodepoints.kt`. A4 means extending this script (scan Kotlin for `PixelSymbols`/codepoint use, or share
  one list), not adding `subset-android-icons.py`. The APK is dominated by `classes.dex` (3.25 MB) and
  `resources.arsc` (1.10 MB); fonts are 0.33 MB and native libs ~10 KB per ABI, so the "≤3.5 MB" APK estimate rests
  on `isShrinkResources` and R8, not on fonts or ABI filters. Re-estimate after measuring.
- The Xcode scheme has no tests; the Swift gate is `swift test --package-path macos`.

### 10.4 Phase 1: USB Auto-Upgrade + zero-risk quick wins (Tasks 2-7)

Files: `crates/conduit-transport/src/{usb_watch.rs (new), manager.rs, hooks.rs, bridge.rs, notifications/feed.rs,
handoff.rs, apps_camera.rs, telemetry.rs, lib.rs}`, `crates/conduit-vfs/src/transfer.rs`,
`crates/conduit-webdav/src/dav.rs`, `crates/conduit-ffi/src/{lib.rs, media.rs, share.rs}`,
`macos/Conduit/{TunnelModel,AppDelegate,AdbTarget,PairingController,PhoneAppLauncher}.swift`, Android
`CompanionService.kt`, `NotificationRelayService.kt`, `TelemetryBridge.kt`.

Upgrade state machine: ActiveLan -> (USB present ≥1.5 s, Auto, not busy, hold-down expired) Preflight
(spawned; A5) -> Quiesce (stop pulling `cmd_rx`, wait for no pending calls **and** `active_transfers == 0`, cap
3 s, else retry later) -> Handshake (5 s; Wi-Fi stays alive: 10 s ping timeout, phone 15 s read timeout; failure
keeps Wi-Fi) -> DrainLan (read the Wi-Fi `frame_rx` until EOF from the phone's `swapSession`, cap 1 s, pushes in
order) -> ActiveUsb (`CycleEnd::Upgraded{stream, cipher}`; route Wifi -> Usb with no Disconnected/Reconnecting;
`sys.hello`; `session_epoch += 1`). USB absent while on USB ends the session at once and goes straight to
`race_lan` (last good Wi-Fi host first).

Busy = pending calls, `active_transfers > 0`, a media frame in the last 2 s, or live ADB-bridge sessions > 0.
Anti-flap: `device` state only (never `unauthorized`/`offline`), continuous 1.5 s; upgrade failure backoff 5 s ->
60 s; if the USB session dies within 30 s of an upgrade, double the debounce (cap 30 s). No duplicates: feeds key on
`session_epoch`, the notification tracker resyncs silently by signature, Swift sees exactly one route change.

| Task | Content | Tests |
|---|---|---|
| 2 | `usb_watch.rs` behind a `UsbPresenceSource` trait; debounced `watch<UsbPresence>` on `TransportHandle`; A6 | parser fixtures (V2437, Arduino line, `unauthorized`, `offline`, `:5555`, `._adb-tls-connect._tcp`, `127.0.0.1:`); paused-time debounce |
| 3 | Fast unplug failover: Absent ends a USB session; Auto with Absent skips `try_usb` and the 250 ms backoff | `lan_failover.rs`: Wi-Fi Active < 1 s, `ensure_forward` not called |
| 4 | `session_epoch` (`watch<u64>`), migrate the six feeds (4.1) from "became Active" to "Active and epoch changed" | full suite green; one epoch per session |
| 5 | Upgrade engine + A1 + A5 + bridge live-session counter; `UsbOnly`/`WifiOnly` untouched | mock phone copying `swapSession`: promotes, no Reconnecting, one route change, in-flight call completes, queued calls answered on USB, multi-chunk upload with gaps never interrupted (upgrade after commit), busy bridge defers, preflight failure keeps Wi-Fi, flapping makes no attempts, no duplicate notification `Added`; A5 tests: listening mock never calls `start_service`; accept-then-close before AUTH_CHALLENGE calls it once then promotes; local `ECONNREFUSED` also falls back; `AuthErr(BadProof)` never calls it |
| 6 | FFI `subscribe_usb_presence`; `TunnelModel` drops `refreshUsbPresence`/`probePhoneSerial`/10 s loop/`Thread.sleep` spin; `AdbTarget` from the listener; no plain-adb fallback | SwiftPM + xcodebuild; live replug shows USB within ~3 s |
| 7 | Quick wins. Mac: compute/store `routeMedium` in `applyRoute`; load credentials once off main and pass them to `connect(secret:)`. Android: `scheduleNetworkRebind` no-op with Wireless Mode off; bind retry backoff 1 s -> 30 s; skip `toRecord`/dispatch with no Mac connected; `call.refresh()` emits only on change; recycle the scaled artwork bitmap | Gradle tests for the rebind gate and backoff helper, `TelemetryStateTest`, a Swift helper test |

Targets: unplug -> Wi-Fi p95 < 1 s; replug -> USB p50 ≤ 3 s; 0 aborted RPCs / 0 Reconnecting during an upgrade;
idle adb spawns 6/min -> 0/min; Keychain reads at launch 2 (one on main) -> 1 off main. Risk medium (handshake
edge cases; OriginOS `unauthorized` after lock; Shizuku/wireless-debugging serials). Verify: four gates; on the
V2437 20 unplug/replug cycles with the probe; replug during a 1 GiB upload (byte-identical, upgrade after commit);
replug during PC Mode over the bridge (must defer).

**Status 2026-12-06 (implemented):**
- **Task 2:** `conduit-transport/src/usb_watch.rs`, one `adb track-devices -l` with no polling. Present needs 1.5 s; Absent is immediate. Every candidate is verified with `pm path`, even a single one, and zero or several verified phones mean none. Hooks use the watched serial.
- **Task 3:** in Auto, an absent phone skips USB, and a USB session that loses its cable retries at once. A plug-in or unplug wakes the backoff wait, and a failed USB handshake falls back to Wi-Fi in the same attempt.
- **Task 4:** done as the `session_epoch` watch. The six feeds already resync on every `Active` notification. The camera-orientation and wireless-media feeds also end on an epoch change. On the Mac, `AppDelegate.sessionReplaced()` re-arms per-session state: camera watch, wireless stream, flashlight, Files.
- **Task 5:** prepare (forward, dial, hello→challenge) runs while commands flow. Quiesce is ≤ 2 s, inside the phone's 3 s pre-auth window; calls are held, not refused; Disconnect and mode changes stay live. Then proof, then drain ≤ 1 s. Retries back off 5 s → 60 s.
- **Busy gates:** the A1 `BusyGuard` on VFS, WebDAV and share transfers; media within 2 s; `set_route_hold` while scrcpy streams over the bridge or a wireless H.264 stream is not idle.
- **Task 6:** partial. Swift takes presence from `subscribe_usb_presence`, and the 10 s probe loop is gone. Still open: the plain-adb fallback in `PairingController.runAdb` and `PhoneAppLauncher`.
- **Task 7:** not started.
- **Tests:** 13 in `tests/usb_upgrade.rs`, plus watcher and guard tests.
- **Live check on the paired phone over its hotspot (Debug build, from the `tunnel` log):** 4 unplugs reached Wi-Fi `Active` 36–81 ms after detection; 4 replugs reached USB 67–116 ms after presence, with no `Reconnecting`. Release `rtt_probe --replug-cycles/--failover-cycles` numbers are still to be taken.

### 10.5 Phase 2: Rust transport/protocol (Tasks 8-10)

| Task | Content | Tests |
|---|---|---|
| 8 | In-place AEAD: `seal_frame` builds `[header|payload]` and uses `encrypt_in_place_detached` + tag; `open_frame` decrypts in the `read_wire` buffer; `from_frame` / `ReadChunk` take ownership instead of `to_vec` | existing round-trip/tamper/MITM tests; byte compatibility with Kotlin `AeadSessionTest` vectors |
| 9 | Writer task with Control vs Bulk QoS lanes (control = ping/pong/hello/frames < 16 KiB; at most one bulk frame between control checks); pipelined windows: VFS upload 4, WebDAV PUT 2, WebDAV GET prefetch 4, share download 2; keep A1 guards | ping RTT bound with 4 chunks in flight; byte-identical results; `.conduit-part` rename still happens |
| 10 | `[profile.release] debug = 0, strip = "debuginfo"`; `[profile.dev.package."*"] opt-level = 2`; `uniffi/cli` behind a `bindgen` feature with `required-features` on the bin (update `build-rust-ffi.sh`); cap `CachingVfs.dirs` at 256 directories (LRU). **Rejected: `panic = "abort"`.** | `cargo test --workspace`, cache eviction test |

Targets: upload throughput ≥2x, Mac CPU per GB -20%, ping p95 under upload ≤ idle + 30 ms, faster clean FFI build.

### 10.6 Phase 3: macOS (Tasks 11-13)

| Task | Content |
|---|---|
| 11 | Break up `storeDidChange` fan-out: latency, battery and media in small `ObservableObject`s observed only by the views showing them (macOS 13: no `@Observable`); rebuild the status menu lazily in `NSMenuDelegate.menuNeedsUpdate`; status title only on state change |
| 12 | Cache sorted notifications, the filtered app list (debounced search) and the 819-theme search; decode `AppCatalogStore` icons off main; `TimelineView` `minimumInterval` 1/30; clipboard timer only while connected; release the workspace `NSHostingController` on close with A2 |
| 13 | `scripts/create-local-signing-cert.sh` (decision 3); keep the session key in memory after the first read, zeroize on unpair; `ScrcpyRouteTuning` per A3 and 10.3; update the swift steering rule (decision 1) |

Targets: ~0 whole-app redraws per idle minute on Home; idle CPU with the window closed < 0.1%; lower RSS after
close; 0 Keychain prompts per rebuild. Verify with a debug-only `_printChanges` counter, `footprint`, `top idlew`,
`ScrcpyCommandBuilderTests` per route and session kind (PC Mode and Camera geometry unchanged).

### 10.7 Phase 4: Android (Tasks 14-16)

| Task | Content |
|---|---|
| 14 | One `Cipher` per direction re-initialized per nonce; seal into one array after the header (3 -> 1 allocation per frame); coalesce `Updated` per key over 250 ms (`Added`/`Removed` immediate) |
| 15 | Hidden tabs read status lazily; request high refresh rate only while animating (the waiting screen's `PulseDot` holds 120 Hz); fix the API 29 All Files mismatch |
| 16 | `isShrinkResources = true`; `arm64-v8a` ABI filter for release/optimized only; optional release signing from a git-ignored `keystore.properties`; A4 via `build-android-symbols.py` (10.3); keep the `ShellClipboardAgent` keep rule; do not remove appcompat/material (out of scope) |

Targets: sealed-frame allocations 3 -> 1; progress-notification pushes ≤4/s per key; no continuous 120 Hz redraw
while waiting; APK size re-estimated per 10.3. Verify: `./gradlew test`, `dumpsys meminfo` / `gfxinfo` / `power`,
unchanged notification latency.

### 10.7a Status 2026-12-08: audit sweep on `opt/audit-sweep`

Phases 2-4 (Tasks 8-16) and the approved audit fixes from `docs/audit/fable-5-2-audit.md` and
`docs/audit/senior-code-review.md` were implemented in six commits, each gated by `cargo test --workspace`,
`swift test`, the unsigned Debug `xcodebuild` and the Gradle unit tests + `assembleOptimized`. Item-by-item
changes, deviations, test names and before/after numbers are in `docs/audit/IMPLEMENTATION_LOG.md`. Highlights:
in-place AEAD and control/bulk writer lanes with pipelined transfers (wire bytes unchanged); one
`SessionSnapshot` watch and FFI `subscribe_session` replacing the five session channels (R-02) and one Swift
`FfiStream` replacing the listener bridge classes (R-03); `libconduit_ffi.a` 195.4 MB -> about 82 MB; optimized
APK 5.05 MB -> 4.32 MB. None of it was measured or exercised on the V2437 (no `adb` in the sweep): the
Release probe re-measurements (section 9 targets) and on-device checks listed in the log are still owed, and
the phone needs the new APK for the alerting flag (R-14) and the Android fixes.

Wave 2 (Batches 7-12, same branch, same gates) finished the remaining approved items: Rust hardening
(F-36..F-48, lenient message tails except auth/pairing/stream (R-16), typed errors (R-18), `dav.rs` split into
`dav/`), macOS lifecycles (one `ProcessRunner`, sleep/wake via FFI `probe_now` (R-06), PC Mode re-plan on screen
changes (R-35), off-subnet dialing dropped with the hotspot gateway kept (F-19)), Android services (interface-scoped
wildcard listener (F-08), per-source pre-auth slots (F-09), latched Wireless scrcpy kill switch (F-18),
`CompanionPrefs`/`SessionRegistry` split), Compose accessibility and `QrPairViewModel` (R-72..R-84), and supply
chain pins (scrcpy commit + server SHA-256, action SHAs, Gradle wrapper checksum; F-30, F-31, F-62). Still not
exercised on the V2437 or in a running Mac app; see the log's Wave 2 summary for the owed checks.

### 10.7b Zero-touch connection (2026-12-12, uncommitted on `opt/audit-sweep`)

Goal from the user: the Mac and phone should connect like Apple devices: no clicks for the handshake, silent in the
background, nothing to set up. Ground truth before the change (Mac `tunnel` log, 4 days): the problems were
`connectionRefused` (phone listener loopback-only), `phoneUnreachable`, `localNetworkBlocked` and `usbUnavailable`;
no `authRejected`. The phone was paired, Wireless Mode on, service foreground at the time of the check.

| Piece | Where | What it does |
|---|---|---|
| Zero-click USB pairing ("trust this computer") | `conduit-transport/src/usb_pair.rs`, FFI `pair_over_usb`, `UsbPairing.kt`, `CompanionStateProvider` path `usb_pair`, `PairingSessionManager.startUsbPairing` | The adb-authorized cable is the trust step. Mac: `adb -s <serial> shell content query --uri content://com.conduit.companion.state/usb_pair` -> phone opens a one-shot 30 s loopback `PairingServer` (1 attempt) and answers `uri=conduit://pair?...` (or `error=off|paused|denied|busy`); Mac `adb -s <serial> forward tcp:0 tcp:<port>`, runs the normal pinned P-256 pairing through it (`pairing::pair_at`, the port is not in the transcript), removes the forward. Phone: caller must be UID 0/2000 (checked in code, plus the manifest's DUMP read permission); "turned off" and "paused" refuse; Wireless Mode on; revoke + rebind as F-10; "Paired over USB" notice. Token stays in `Zeroizing` buffers, never logged |
| When it runs | `ConduitHelpers/AutoConnect.swift` `UsbAutoPairPolicy`, `AutoConnectController.swift` | Unpaired Mac + verified USB phone -> pair. An explicit Unpair is "Forget This Device": the phone on the cable is left alone until it is unplugged and plugged in again. Paired Mac whose key the phone rejects over USB (`AuthFailed` is a refusal in Auto, so it is never masked by the Wi-Fi fallback) -> re-pair. One success per plug, failures back off 5/20/60 s then stop until replug, phone refusals retry after 60 s, an old phone app (no `usb_pair` row) is not asked again that plug, a phone paired < 10 min ago is never re-paired (watcher hand-over). Off: Settings › Pair Automatically over USB |
| USB watch before pairing | FFI `UsbPhoneWatcher` | Same `track-devices` + `pm path` resolution as the client's watcher, used only while no client exists; also sets `AdbTarget.shared.serial` so code pairing's `adb forward` has `-s`. `PairingController.runAdb` no longer runs plain `adb` when no serial is known (rule 2 gap closed for pairing; `PhoneAppLauncher` still open) |
| Open at Login | `AutoConnectController` (`SMAppService.mainApp`), `LoginItemPolicy` | First launch of an installed copy (`/Applications`, `~/Applications`) registers once; afterwards only the user's choice counts (Settings › Open at Login, or System Settings). Builds staged by `run-macos.sh` never register |
| Fresh Wi-Fi on unplug | `LanDiscoveryController.usbDetached`, `TunnelModel.onUsbDetached` | Re-reads the Wi-Fi gateway and local subnets when the cable is pulled and 2 s after every network path change, so a Mac that just joined the phone's hotspot does not fail over with a stale, empty endpoint list |
| One-time phone setup | `ConduitHelpers/PhoneSetup.swift`, `AutoConnectController.setUpPhone` | After a zero-click USB pairing only: for each of Notification access (`cmd notification allow_listener`), All Files Access (`appops set --uid ... MANAGE_EXTERNAL_STORAGE allow`) and POST_NOTIFICATIONS (`pm grant`), check, grant if missing, read back; Settings shows what still needs the phone. Fixed argv, `-s <serial>` only. A later user revoke stays revoked (not re-run until the next zero-click pairing) |
| Phone comes back by itself | `BootReceiver.kt` (`BOOT_COMPLETED`, `MY_PACKAGE_REPLACED`) | Starts `CompanionService` (connectedDevice type) for a paired phone not turned off, so Wi-Fi reconnects after a reboot or an app update without opening the app |
| Wi-Fi without a toggle | `UsbPairing.persist`, `PairingSessionManager.startPairing` | Code pairing turns Wireless Mode on, as QR pairing already did. Zero-click USB pairing turns it on only when nothing was ever stored (`UsbPairing.wirelessAfterPairing`): an explicit Off on the phone sticks |
| Phone-side Unpair | (no change) | A phone with no key closes the socket before `AUTH_CHALLENGE` (`CompanionService` `secretCache.copyFor` null), so the Mac sees a closed connection, not `authRejected`, and never re-pairs it by itself |

Tests: Rust `usb_pair` (7), `pairing::pair_at_works_through_a_forward_on_another_port`, FFI `usb_pair` (3);
Swift `UsbAutoPairPolicyTests` (13), `PhoneSetupTests` (5); Android `UsbPairingTest` (6), `SecureKeyStoreTest.hasStoredCredentialsFollowsSaveAndWipe`.
Gates on 2026-12-12: `cargo test --workspace` 434 passed; `swift test` 337 Swift Testing + XCTest, 0 failures;
unsigned Debug `xcodebuild` succeeded; Gradle 437 unit tests + `assembleOptimized` (4.3 MB), `ShellContext` count 0.

Live on the V2437 (2026-12-12, details in `V2437-OriginOS6.md`): Unpair, then replug -> paired with no click in
3.5 s after the cable came back and `active` over USB 3.2 s later; Unpair holds while the phone stays plugged in
("Forget This Device", added after the first live run re-paired at once); `MY_PACKAGE_REPLACED` restarted the
service after `adb install -r`; a phone reboot with Conduit quit on the Mac brought `CompanionService` back via
`BOOT_COMPLETED` ~20 s after boot with no app opened; on the phone's hotspot an unplug reached Wi-Fi `active` in
1.3 s and a replug moved back to USB 2.4 s after enumeration. The first unplug right after the Mac joined the
hotspot took 27 s (empty endpoint list); `LanDiscoveryController` now re-reads the gateway and subnets on USB
detach and 2 s after every path change, and the repro (Wi-Fi rejoin, USB dropped 41 ms after DHCP) then failed
over in 0.98 s. BadProof self-heal: phone re-keyed by a throwaway pairing -> Mac re-paired 1.3 s after
`authRejected`, phone setup 3/3 verified, back on USB 3.4 s later. Login item: a Release build installed to `/Applications` registered itself on first
launch (`backgroundtaskmanagementd` `registerLaunchItem`; `sfltool dumpbtm`: type app, enabled, allowed). Local APKs need
`-PconduitVersionCode=<yyyymmddNN>` to install over a release build (versionCode 1 is refused as a downgrade). Still manual and unavoidable: the one-time "Allow USB debugging" prompt on
the phone, Notification access / All Files Access (Android Restricted Settings), and macOS Local Network approval.

### 10.7c Phone behind a router (2026-12-12)

Layout: the phone Ethernet-tethers a home router (USB-C gigabit adapter with PD pass-through) and the Mac sits
on that router's LAN. The phone is then hop 2 from the Mac, its tether address changes every tethering session
(seen `10.20.40.50`, then `10.20.30.40` after a reboot), Bonjour cannot cross the router's NAT and the Mac's
gateway is the router, so no existing candidate reaches it.

| Piece | Where | What it does |
|---|---|---|
| Setting | Settings › Find Phone Behind a Router, `DefaultsKey.findPhoneBehindRouter` (default **off**) | Opt-in: on other networks the hops behind the router are somebody else's routers |
| Probe | `LanHostInspector.upstreamHopsIPv4` | One unprivileged ICMP datagram echo each with TTL 2, 3 and 4 (sequence = TTL) toward TEST-NET-1 `192.0.2.1` (never routed, so nothing leaves the local path). The answering hops, nearest first, stopping at the first one that is not RFC 1918 (the carrier side), without the Mac's own gateway (`usableUpstreamHops` in `LanEndpointHelpers+Upstream.swift`). `UpstreamHopTracker` keeps answers per TTL behind one gateway (a lost Time Exceeded never drops the phone) and, once a session connects to a hop, caps later sweeps and dials at that hop's TTL so the carrier's equipment past the phone is never probed or dialed again; the cap lifts after 8 sweeps (about 2 min) without a connection. `race_lan` keeps the first hop that accepts TCP 27777 (routers in front refuse); v3 then proves it is the paired phone |
| When | `LanDiscoveryController.probeUpstreamHop` | On pairing load, tunnel drop, USB detach, 2 s after a path change, and every 15 s while disconnected; never on the phone's own hotspot (`macIsOnPhoneHotspot`) |
| F-19 | `appendingUpstreamHops` after `dialableCandidates` | The hops are appended, nearest first, after the on-subnet candidates only while the Mac's default gateway is the one they were found behind; a gateway change drops them. The 250 ms dial stagger lets a router in front of the phone refuse before the phone is dialed |

Not done: a Tailscale fallback. The phone's F-08 guard closes peers that arrive on `tun*` before the handshake, and
Tailscale Mac to phone only goes via DERP here (the router's WAN is private, so UPnP maps nothing).

Live (2026-12-12, Release in `/Applications`): Mac on the router's Wi-Fi `192.168.0.81`, phone tether
`10.20.30.40`; the app connected `192.168.0.81 -> 10.20.30.40:27777` on its own and held past the 3 s pre-auth
timeout; Encrypted Wi-Fi mirror with Conduit Input taps. Tests: Swift `LanUpstreamHelpersTests` (6).

2026-12-13, two routers: the Mac sat behind an extender in front of the router, so TTL 1 and 2 answered with
routers and the phone was hop 3 (vivo Office Kit used that same address; Conduit's 27777 accepted a TCP
connection there). The TTL-2-only probe could never offer it. Now TTL 2-4 (anywhere-link plan, Phase 0,
`docs/design/2026-12-13-anywhere-link-plan.md`). Tests: `LanUpstreamHelpersTests` (15).

#### The phone over this Mac's network cable (2026-12-26)

Settings › Use the Network Cable (`DefaultsKey.useNetworkCable`, default **off**; Mac only so far). With Ethernet and
Wi-Fi on the same router macOS sends everything over Wi-Fi; Conduit ties its own sockets to the cable, nothing else on
the Mac changes.

| Part | Where | Rule |
|---|---|---|
| Which cable | `CableChoice.pick`, `LanHostInspector.networkCable` | Wired, with a router, and on the Wi-Fi's network (`NetworkSignature`: router address + hardware address); or macOS's own first choice; or the only network (Wi-Fi off or an access point). Any other cable is left alone (F-19) |
| Dialling | `conduit-transport/src/dial.rs` (`Cable`, `IP_BOUND_IF` through `socket2`) | Cable first, the usual way 125 ms later or at once when the cable fails. The session and the adb bridge read the same `Cable` at each dial; USB, pairing and loopback never |
| A live session | `redial_when_idle` | Moves by connecting again, never under a mirror, stream, transfer or call. The bridge follows when no phone window or sound runs |
| Address gone | `TunnelModel.networkPathChanged` | The Mac lost the address the session runs on: a 2 s probe instead of the ping timeout |

Live on the V2437 behind the router, 100 Mbit adapter, Release: session and bridge both from the cable's address, pill
"Ethernet". Ping 1.5 ms (Wi-Fi 3.6), 32 KB there and back 5.3 ms (7.4), bulk through the bridge 9.8 MB/s (16-17). Not
seen yet: Wi-Fi turned into an access point under a running mirror; pulling the cable. The Linux app has no setting
for it (the core works there; `linux/` only needs the choice and the row).

Bit rate over the cable (2026-12-26, V2437, 100 Mbit adapter, sound as its own raw stream with a 200 ms buffer, one
24 s run each; gaps = silence scrcpy had to insert):

| Mirror | Swiping the home screen | Opening and switching apps all the time |
|---|---|---|
| 6 Mbit/s, 1600 px | 0 ms | 102 ms |
| 12, 1920 px | 0 ms | 77 ms |
| 16, 1920 px | 0 ms | 102 ms |
| 24, 1920 px | 0 ms | 316 ms, and 220 ms dropped |

So up to 16 the picture costs the sound nothing here; what is left comes from the phone starting apps. A 260 or 300 ms
buffer was not clearly better. Hence `ScrcpyRouteTuning.Route.cable` (this Mac on its cable **and** the phone found behind the
router, i.e. the phone feeds it: `LanDiscoveryController.isWiredToPhone`): Balanced is not lowered, PC Mode gets its
16 Mbit/s (not measured on its own), 16 stays the limit. A Mac on Ethernet with the phone on Wi-Fi keeps the gentle
settings. The slider says so when the Mirror gets less than it shows (`bitRateNote`).

### 10.7d Full features behind the router: shared 5555 and auto-arm (2026-12-12)

Layout as in 10.7c: the phone's only USB-C port feeds the Ethernet adapter, so it is a USB host and the Mac has no
USB adb. Mirror, PC Mode, App Windows and Camera need scrcpy, so adb shell; off the cable that means the encrypted
ADB bridge, which forwards to adbd's TCP port on the phone. Only a USB adb session can open that port (`adb tcpip`),
and it closes at every reboot. Without it the Mac falls back to the app-only stream: Mirror and Camera need a tap on
the phone each time, PC Mode and App Windows do not exist.

| Decision / piece | Where | What |
|---|---|---|
| Shared port (user decision) | `conduit-protocol::adb_bridge::SHARED_ADB_PORT`, `AdbBridgeWire.SHARED_ADB_PORT`, `WirelessScrcpy.sharedPort` | adbd listens on one TCP port; Shizuku's start script needs 5555. Conduit arms 5555 (reuses it when already listening), never moves adbd elsewhere, and its disarm leaves it open (`disarmClosesPort`). The dynamic range stays valid for older arms. Only ever reached through the bridge (`127.0.0.1:5555` on the phone) |
| Auto-arm on plug-in | `WirelessScrcpyController.autoArmIfNeeded`, `WirelessScrcpy.shouldAutoArm` | Phone on USB + tunnel up + not already armed on 5555 -> arm, once per plug-in. The guard survives the arm's own adbd restart (`autoArmGuard`). `DefaultsKey.wirelessAutoArm` (default on) goes off when the user turns Wireless scrcpy off. The phone's F-18 latch still refuses (409) |
| Persistence attempt | `arm()` | Tries `setprop persist.adb.tcp.port 5555` and reads it back. **Refused on the V2437** ("Failed to set property", SELinux), so after a reboot the phone needs a few seconds on the cable. Cable-free re-arm (`shouldRearmWithoutCable`) runs only if the read-back held; Unpair and switching off reset it to 0 |
| Logging | `com.conduit.mac:wirelessScrcpy` | auto-arm start, arm result (port, reused/moved, persisted), failures, bridge connected. No serials |

Live (2026-12-12, one cable visit): plug-in -> auto-arm done on 5555 in 2.4 s; adapter back -> tunnel through the
router `active`, bridge connected and verified 0.16 s later; through the bridge adb shell round trip 45-49 ms, bulk
137 Mbit/s (64 MiB). The user confirmed Mirror (touch and keys), PC Mode, an App Window and Camera all work with no
tap on the phone. Rejected: Wireless debugging (needs the phone on Wi-Fi as a client of its own downstream router,
a routing-loop risk for the whole house).

### 10.7e No cable after a reboot: the phone as a local-only Wi-Fi client + Wireless debugging (2026-12-12)

Network side (user's router and phone, not code): the phone also joins the router's Wi-Fi with a static address
outside the router's DHCP pool and a **gateway address nobody owns** (also outside the pool), DNS the router, router
IPv6 off. Its Wi-Fi then never validates, so cellular stays the default network and tethering's upstream (with the
router as gateway the house internet looped: down 10-20 s every 30-40 s). Exact addresses: the V2437 notes. Connecting to that network by hand makes Android try it as
default for ~15 s (an outage); auto-joins do not (measured: 100% / p95 81 ms over 3 min). Details in the V2437 notes.

| Piece | Where | What |
|---|---|---|
| Keep Wireless debugging on | `AdbWifiKeeper.kt` (pure `shouldEnable`, `heldAfterWrite`), called when the paired Mac's control session is installed over the LAN | Sets `adb_wifi_enabled=1` (Android clears it at boot) only with `WRITE_SECURE_SETTINGS` granted by `pm grant` over adb, Wireless scrcpy on in the phone app (F-18 not latched), paired, and on Wi-Fi; so only on a network where the Mac is. Reads it back after 3 s: if Android cleared it (a network not marked "Always allow", where Android asks instead) it stops until the next boot |
| Find it | `AdbTlsLocator.swift` | `/usr/bin/dns-sd -B _adb-tls-connect._tcp` then `-L <instance>` (4 s each, `parseTlsBrowse` / `parseTlsLookupPort`), only the instance `adb-<armed serial>-…` (`serialFromTlsInstance`); the host is the tunnel's verified LAN address. **Not `NWBrowser`**: mDNSResponder answered the app's browse with NoAuth ("Info.plist(NSBonjourServices) does not allow '_adb-tls-connect._tcp.'") even with the type declared in `Info.plist`, a new CFBundleVersion and mDNSResponder restarted; the type stays declared A phone that announces itself again while its old entry is known gets ` (2)` added and the old name keeps a dead port: every entry is tried, the newest first, and only a port that answers counts (`tlsInstances`, `nc -z`; Linux `announced_serial_no`, `lan::answers`). A dead port alone is a miss: searched again after 10 s, not 10 min |
| Re-arm | `WirelessScrcpyController.rearmViaWirelessDebugging` | The phone lost its port (restart) while this Mac still holds it, or the armed bridge failed 2 connects in a row (adbd moved: `adb usb`, another tool). Not after the user's own Disarm (`macArmed`). A search that finds nothing backs off 30 s, 2, 5, 10 min (`wirelessDebuggingBackoff`); 10 min after a failed re-arm; a new connection resets it: `adb connect` the paired TLS port, verify `ro.serialno`, `adb tcpip 5555` only if adbd is elsewhere, `adb.bridge.arm 5555`, `adb disconnect`; the bridge connect that follows verifies it |

One-time setup: Wireless debugging paired with this Mac (pairing code), "Always allow on this network",
`pm grant com.conduit.companion android.permission.WRITE_SECURE_SETTINGS`.

Live (2026-12-12): keeper (then triggered on service start; now on a LAN session): `adb_wifi_enabled` set to 0,
then the trigger -> back to 1 after 1 s, advertised, no prompt. Repair: `adb usb` closed 5555 at 19:51:28 -> 2 failed bridge connects -> lookup 19:53:11 -> re-armed
("moved") 19:53:23 -> bridge verified 19:53:23.9 (117 s, almost all of it detecting the loss; after a reboot the
phone reports "not armed" at once). Not yet seen: a real phone reboot end to end (it cuts the house internet).
Tests: Swift `WirelessScrcpyHelpersTests` (serial/instance parsing, dns-sd parsing, re-arm policy), Android
`AdbWifiKeeperTest` (5).

Fix (2026-12-16): arm with no cable on the same network. Live failure: the switch on, Wireless debugging
advertising the V2437, but the Mac had forgotten its armed port (switch off/on away from the cable), and the
policy only repaired a port this Mac still held (`macArmed`), so the UI said "Needs cable once" and Mirror fell
back to the app's H.264 screen capture (PC Mode off). Now `shouldRearmViaWirelessDebugging` also arms when the
switch is on and the user has not pressed Disarm (`userDisarmed`, `DefaultsKey.wirelessUserDisarmed`, set by
Disarm and idle auto-disarm, cleared by Arm, the switch, a plug-in arm, a successful re-arm and Unpair). Arm in
Settings (and the shortcut) arms over Wireless debugging when unplugged ("Arm over Wi-Fi", reports a miss);
turning the switch on unplugged does the same. The first miss retries after 10 s, not 30 s (the phone enables
Wireless debugging only once the LAN session is up, so the search at session start often misses). Still needs
the phone's serial from one earlier USB arm (identity check). Live before the change: restoring the port default
let the old build re-arm in 12 s (searching 10:24:08, moved to 5555, bridge verified 10:24:20). Live after it
(Debug build of this tree, no cable, same Wi-Fi): switch off -> on: searching (user) -> reused 5555 -> bridge
verified in 9.3 s; Disarm held for 50 s with no search; Arm over Wi-Fi -> bridge verified in 9.0 s; relaunch ->
bridge verified with no search; Mirror started stock scrcpy on the bridge serial.

Fix (2026-12-27): arm with no cable after a new pairing. Live failure: Unpair and pair again over Wi-Fi, Wireless
debugging on and paired with this Mac, and nothing armed, with no log line. Two gates: Unpair forgets
`armedSerialNo`, which every cable-free path asked for, and the phone switches Wireless scrcpy off with every new
pairing (`revokeAdbBridge`), which only a plug-in switched on again. Now (user decision, 2026-12-27), with no
serial known, `armNewPhoneOnOpenPort` first tries 5555 through the encrypted bridge and learns `ro.serialno`
there (the tunnel is authenticated, so it is the paired phone's own adbd; the companion must be installed). If
the port is closed, `AdbTlsLocator` takes the Wireless debugging service at the tunnel's own address, only when
all entries there name one serial, and the bridge must confirm that serial or it is forgotten again
(`serialUnconfirmed`). The phone's switch is turned on as on the cable; its kill switch (409) still refuses and
is not asked again on that connection (`phoneSwitchRefused`). Linux finds such a phone through `adb devices`
(`wifi_adb`) but still waits for the phone's switch (`away_from_the_cable` asks for `enabled`).

### 10.7f Anywhere link + no-adb mirror, overnight build (2026-12-13, uncommitted)

Plan: `docs/design/2026-12-13-anywhere-link-plan.md` (research, Office Kit findings summary, phases, security
model). Office Kit details are in the git-ignored probe notes. None of the phone-side work below has run on the
V2437 yet: the phone had no adb tonight (5555 closed since its last restart), so every Android result is
unit-tested only.

| Piece | Where | State |
|---|---|---|
| Phase 0: phone at any router depth | `UpstreamHopTracker`, `upstreamHopsIPv4` (10.7c) | Live on the Mac: connected to the phone over the router by itself (one-router layout; the two-router case is unit-tested and the phone's 27777 answered at hop 3 the same day) |
| Live pointer input | Rust `TouchEvent` / `ScrollEvent` (`media.touch` / `media.scroll`, `CAP_LIVE_INPUT = 1 << 2`), FFI `send_wireless_touch` / `send_wireless_scroll` / `peer_supports_live_input`; Mac `TouchBatcher` (one call in flight, moves merged, Down/Up never merged), `ScrollDragMapper` (trackpad scroll = touch drag, starts inset 12% from the edges, nothing sent under 1.5% movement); phone `LiveInput` (own thread, answers at once) + pure `StrokePlanner` / `WheelPlanner` (continued strokes, each segment starts at the last end, segment = real time since the last, wheel finger rests 120 ms before lifting so nothing flings) | Unit-tested both ends. Old phones: the Mac falls back to taps/swipes (`peer_supports_live_input` false, or a 404). Old Macs never call the new methods |
| Tap-free start | `CompanionService.launchMirrorConsent` starts the consent activity from the accessibility service's context (BAL-exempt bind); notification only after 2.5 s without an answer. `MirrorConsentActivity` asks for the whole screen (`createConfigForDefaultDisplay`, API 34+) | Needs `PROJECT_MEDIA` granted once (`scripts/probes/anywhere-spike.sh grant`) and Conduit Input on; unverified on OriginOS |
| Encoder | `H264SurfaceEncoder`: encoder-default profile, VBR, IDR every 10 s (+ on loss/request), `max-fps-to-encoder`, `KEY_PRIORITY 0`, `KEY_LATENCY 1`; Baseline only in the fallback configuration | Unmeasured |
| Mac decode | `VideoToolboxDecoder.submit`: no `._1xRealTimePlayback` | Unmeasured |
| Stats | `StreamStats` + `StreamStatsRecorder`: every 10 s `com.conduit.mac` / `mirror-stats` logs fps, kbps, lateness p50/p95 against the stream's best delay, max gap, stalls over 200 ms, pictures shown/s | `log show --info --predicate 'category == "mirror-stats"'` |
| Cable visit | `scripts/probes/anywhere-spike.sh check / install / grant / enable-input / revoke / all` | Serial rules as `perf-baseline.sh`; results in `scripts/probes/results/` (yes/no only) |

| Typing (separate slice) | Rust `KeyPress`, `encode_text_input` / `decode_text_input`, `EditAction` (`media.key` / `.text` / `.edit`, `CAP_KEYBOARD = 1 << 3`, Android 13+); Mac `PhoneKeys` (Cmd+A/C/X = the field's own menu, Cmd+V = Mac clipboard text in 1 KiB pieces up to 16k characters, Cmd+Z = Ctrl+Z, Option = word moves, Esc = Back; Cmd+W/Q stay the Mac's) and `PhoneInputQueue` (one ordered queue for touches, wheel, keys, text, edits); phone `LiveInput.key/text/edit` via the accessibility `InputMethod` (`flagInputMethodEditor` added to `conduit_input_accessibility.xml`: posture change, the service can now type into the focused field; still no window content; text never logged) | Unit-tested; the service may need turning off and on once on the phone for the new flag to apply (unverified) |

| Phase 1 groundwork: BLE wire | Rust `conduit_protocol::ble` (`BleKeys`: HKDF from the session secret, rotating 8-byte advert token per 15-minute slot, candidate list sealed with ChaCha20-Poly1305 and bound to the Mac's 16-byte challenge, dialable addresses only, at most 6); Kotlin `BleWire.kt` (same bytes) | Golden vector pinned in both (`ble::tests::golden_vector`, `BleWireTest`); token cross-checked with an independent HKDF/HMAC. No radio code yet: the advertiser / GATT server (phone) and CoreBluetooth central (Mac) need the "Nearby devices" and Bluetooth permission prompts, so they wait for a session with the user |

Independent review (same night) found five issues, all fixed and tested: the pointer lift was as long as the
time since the last move, which kills flings once the RTT passes 40 ms (Android drops the velocity), so the lift
is now 1 ms and the wheel holds 60 ms explicitly instead; the delayed consent notification could stack on a
visible dialog and a blocked start waited the full consent timeout, so `MirrorConsentActivity` now reports it
opened, check-and-post runs under `consentLock`, and "nothing could be shown" ends the stream as
`PermissionMissing` (R-53); a lost Up left the phone long-pressing, so `LiveInput` lifts a pointer idle for
10 s and the Mac retries a failed Up/Cancel once; fractional points could fail AOSP's exact-start check for
continued strokes, so points are whole pixels; Escape (Back) bypassed the ordered queue, so it is now a queue item.

Not done tonight: dedicated media connection and `TCP_NOTSENT_LOWAT` (measure first), audio, BLE radio (Phase 1),
far mode, IME composition (dead keys / CJK from the Mac's input methods: only what `NSEvent.characters` yields).
Security notes: the v3 `AUTH_HELLO` a stranger could see carries only version, a random nonce, an ephemeral
public key and the role byte; nothing identifies the user or the Mac.

Overnight soak (cause open): the link held from 22:40 until 23:33, when the phone reset it. About 77 s of
"phone unreachable" followed, then TCP 27777 was refused while the phone still answered ping at the same
address, and it had not recovered by midnight. The Mac sent the phone nothing. A plain process kill would give
"refused" at once, so the gap hints at a network event on the phone first; Office Kit's log cannot tell (it was
not connected then). Candidates: the companion process stopped (vivo background management), or a rebind that
fell back to loopback. Hardening added for the second: `SecureKeyStore.load` now also catches unchecked keystore
errors (which would have killed the accept thread), and the accept loop retries every 5 s when Wireless Mode is
on and paired credentials exist but did not load (before, it stayed loopback-only until the next network event).
`anywhere-spike.sh check` records the service state, pid, battery-optimization exemption, standby bucket and
the last exit reasons, to settle it. Update after midnight: the link came back by itself at 23:47:37 and dropped
26 s later in the same pattern (reset, about 77 s silent, refused). A repeating "silent, then refused" with ping
still answering fits Android or vivo restricting the app's network while the screen is off (Doze / app standby
firewall: incoming SYNs dropped), followed by the process being stopped. If `check` shows
`battery_optimization_exempt no`, `anywhere-spike.sh exempt-battery` adds the exemption (opt-in), and vivo's own
Settings > Battery > Background power consumption management may need "Allow" for Conduit too.
Update at 05:13 (2026-12-14): the user found the phone had run out of battery and dropped into Ultra power saving.
The log fits a frozen app, not a lost network: from 23:33 the phone kept accepting TCP but never finished the
handshake (141 handshakes timed out after 5 s), and 13 short reconnects each died after exactly 15, 20, 25 or 60 s
(the Mac's liveness timeout), i.e. brief power-saving thaw windows. Once the charger went in, the link came back by
itself at 04:55:08 and held with no drop for the 18 min watched. The Mac retried about every 7 s all night (2,627
connects); a capped backoff would cost the phone less while it sleeps (not done, not requested). The phone most
likely restarted too: the Mac kept trying to re-arm 5555 over Wireless debugging and could not, because that lookup
needs the Mac's own network and the phone sits behind the router, so 5555 (and Shizuku) need a USB plug-in.

Morning order (the running Mac app is still the 22:40 build: no beta button, no live input):
1. Quit Conduit on the Mac (otherwise the plug-in starts the companion and re-arms adb mid-script).
2. Unplug the Ethernet adapter (the Mac is offline meanwhile), plug the phone into the Mac.
3. `scripts/probes/anywhere-spike.sh all`: records the state first, then installs (and restarts the companion),
   grants `PROJECT_MEDIA`, enables Conduit Input, records again.
4. `bash scripts/run-macos.sh --release` (Release FFI: the `--dev` one has slow crypto, so its numbers are not
   valid), click "Always Allow" on the Keychain prompt, wait for the USB route, unplug, reconnect Ethernet.
5. Mirror tab: "Try the no-adb mirror (beta)" (shown on any Wi-Fi route): drag, trackpad scroll, wheel, type,
   lock the phone. Then Phone Camera too: it shares the retuned encoder.
6. `log show --info --last 10m --predicate 'category == "mirror-stats"'`, then the same with bridge scrcpy.

Limits of the numbers: `mirror-stats` is lateness against the stream's own best delay (jitter and stalls), not
glass-to-glass latency, and scrcpy logs nothing comparable; the acceptance targets still need a glass-to-glass
measurement (camera on the Mac pointed at both screens, or a frame-counter overlay). If every live gesture fails on
the phone, look first at gesture dispatch: it now runs on the main thread like the old tap code, planning on its
own thread. The 22:40 build still running overnight retries about every 7 s and has the older cap-lift rule
(TTL 3 and 4 were silent, so nothing past the phone was dialed).

### 10.7g Phase 2 spike on the V2437 + Phase 1 BLE finder (2026-12-16, uncommitted)

No cable visit: with Wi-Fi arming fixed (10.7e), every phone step ran over the encrypted bridge (`adb -s
127.0.0.1:<port>`, `ro.serialno` checked first). Install = push, hash check, then `pm install -r` detached on the
phone (`nohup`), since the install restarts the companion that carries the bridge; `MY_PACKAGE_REPLACED` restarts
the service and the bridge was back in under 2 s each time. Rollback copy of the 12 Dec APK kept outside the repo.
Version codes from `-PconduitVersionCode` (the default 1 would be a refused downgrade).

| Spike question (plan 4, Phase 2) | Result on OriginOS 6 |
|---|---|
| `appops set ... PROJECT_MEDIA allow` gives capture with no dialog | Yes: consent activity flashed and closed, encoder started, no tap |
| Start from the accessibility service in the background | Yes (Conduit Input appended to `enabled_accessibility_services`, bound) |
| Grants survive an APK update | Yes (both read back after each install) |
| Continued-stroke drag | Works (home pages followed a Mac trackpad drag) |
| Survive a reboot | Not tested (rule 11) |

Found: a sleeping phone mirrors black. `CompanionService.wakeScreenForMirror` (1 s
`SCREEN_BRIGHT_WAKE_LOCK | ACQUIRE_CAUSES_WAKEUP`, `WAKE_LOCK` permission) now turns the display on when the paired
Mac starts a mirror (verified: Asleep -> Awake). The mirror from sleep was still black, with the keyguard showing
and no `mirror-stats` lines, so the cause is open (keyguard hidden from capture is a guess from one sample; the
earlier awake-and-unlocked run showed frames). No Mac-side "unlock your phone" hint yet. The `mirror-stats` seen
(Debug build, not valid perf numbers) had 1.6-2 s gaps.

**Phase 1 BLE finder** (Office Kit's "BLE hands the Mac the phone's IP", privately):
- Phone `BleBeacon.kt`: while the LAN listener is up (Wireless Mode + paired) and "Nearby devices" is granted and
  Bluetooth is on. Advert = service data `version | token` under `BLE_SERVICE_UUID` (30 of 31 bytes); scan
  response = the UUID; `ADVERTISE_MODE_BALANCED`; restarts at each 15-minute slot. GATT: one characteristic, write
  challenge, long-read the sealed answer (`NetworkAddressHelper.lanReportIps()` + 27777). Answers per device,
  wiped on disconnect, at most 4. Keys from `SecureKeyStore`, wiped on stop/unpair/new pairing.
  "Nearby devices" row in the phone's access list (`AccessId.Nearby`, Android 12+).
- Mac `BleLocator.swift` (CoreBluetooth, main queue, `NSBluetoothAlwaysUsageDescription`): scans (no UUID filter,
  matches service data) only while paired, not USB Only, and the tunnel is trying to reconnect for 6 s (not after
  the user's Disconnect). Crypto in Rust FFI `BleLink` (`matches_advert`, `new_challenge`, `open_answer`). At most
  one exchange per 60 s. Addresses go to `LanDiscoveryController` (`appendingBleEndpoints`: private IPv4 only,
  off-subnet allowed, 10 min TTL). Logs outcomes and counts only (`category == "ble"`).
- Live: token in the scan response took 36-56 s to be seen by macOS; in the advert, found 0.9 s after the scan
  started, addresses 3.2 s after (connect + challenge + read 2.3 s).
- Unproven: a BLE-supplied address has not yet produced a connection by itself (both tests were on one subnet,
  triggered by the user's Disconnect, reconnected by hand). BLE answers are dropped when the Mac's default
  gateway changes (F-19).
- Not done: QR pairing behind a router (reverse dial, plan Phase 1.3), rotating Bonjour name (1.4), candidate
  racing beyond the existing dial list.

Follow-ups the same day:
- **Mirror from sleep, root cause:** Android 14+ refuses `ACQUIRE_CAUSES_WAKEUP` without the `TURN_SCREEN_ON`
  app-op (`appops get` showed `rejectTime` at each attempt). The permission is `signature|privileged|appop` on the
  V2437, so declaring it only lists Conduit under Settings › Apps › Special app access › Turn screen on; the user
  approved `appops set com.conduit.companion TURN_SCREEN_ON allow` (read back; survives updates). Live: Asleep ->
  Awake on mirror start, frames flowing. A first lock-state build crashed the companion
  (`NetworkOnMainThreadException`: the SCREEN_ON receiver sent on the socket); fixed by sending from a thread.
- **Locked-phone hint:** `StreamState.phone_locked` (optional trailing byte; an old phone's 12-byte state reads as
  false, an old Mac ignores it), set from `KeyguardManager.isKeyguardLocked` and re-sent on SCREEN_ON/OFF and
  USER_PRESENT; the Mac shows "Your phone is locked. Unlock it on the phone…" over the (black) picture. A retried
  stream now clears the old "ended" text at once. Unit-tested on all three layers; not seen live (the V2437
  unlocked itself on wake in the retest).
- **Rotating Bonjour name (plan 1.4):** instance `Conduit-<tag>`, TXT `v=3, t=<tag>` (no `id=`), tag =
  HMAC(advert key, "conduit-mdns-tag" || slot)[..8] hex, re-registered at each 15-minute slot
  (`NsdAdvertiser`). Mac: `BleLink.matches_mdns_tag` (slot ±1), still accepts `id=` from older phones; golden
  value pinned in Rust and Kotlin and checked with an independent HMAC. Live: `dns-sd -L` shows only `t` and `v`;
  the Mac logged `bonjour: 1 paired record(s) of 1` and connected 0.5 s later. Still visible: the phone's own
  mDNS host name (`Android_….local`), which Android sets.
- Every redeploy of the self-signed Mac build asks for Keychain access again (login-keychain partition list,
  no Team ID; plan Task 13). An unanswered prompt made the app come up as "not paired" (nothing deleted).

### 10.7h Screen off while mirroring, one-click phone setup, reverse-dial QR pairing (2026-12-16 evening, uncommitted)

| Piece | Where | Live result |
|---|---|---|
| Mirror screen-off | `scripts/scrcpy-screen-power.patch` (SIGTTIN off / SIGTTOU on -> scrcpy `SET_DISPLAY_POWER`, SurfaceControl power mode); `ScrcpySessionManager.setPhonePanel` (only when the bundled binary contains the patch's marker string: an unpatched client would be *stopped* by SIGTTIN); `PhoneQuickActions` shortcut and the Mirror tab's switch apply live | Root cause measured: `cmd display power-off 0` stops display 0's composition on Android 16 (two swipes streamed 1.9 MB with the panel on, 2.4 KB off), so the old toggle froze the mirror. With the patch: panel dark (user confirmed), phone awake and unlocked, two swipes 1.7 MB. scrcpy restores the panel when it exits. PC Mode keeps `cmd display power-off` (its own virtual display keeps composing) |
| One-click phone setup | `PhoneSetup` (Helpers; which grants a phone gets depends on its Android and its maker, 10.7q; then 9: + battery exemption, `TURN_SCREEN_ON`, Nearby devices, `WRITE_SECURE_SETTINGS`, and, consent-only, `PROJECT_MEDIA` + Conduit Input); `PhoneSetupController` + Settings "Set up your phone" card (checks over USB or the verified bridge, "Set up everything" grants and reads each back). The automatic post-USB-pairing run grants the non-sensitive six only | Card read 9/9 over the bridge; a reset `TURN_SCREEN_ON` was detected and re-granted (`9 of 9 in place`). Conduit Input was later found switched off on the phone (not by an app update: reinstall kept it; cause open) and the card restored it |
| Reverse-dial QR pairing (plan 1.3) | Rust `PairKnockKey`, `BleKeys::derive_for_pairing`, transport `ReverseDialer` (dialed streams join the listener's one serve loop), FFI `PairingSessionHandle.dial_phone`, `BleLink.for_pairing_uri`; Kotlin `ReversePairingListener` (knock first, guesses vs probes, LAN peers only), `ReversePairing` (pairing beacon, pauses the paired beacon), QR fallback on an unreachable Mac; Mac `BleLocator(pairingLink:)` during the QR, tries every Conduit GATT service | First live run: the Mac matched the pairing advert but read the *paired* beacon's GATT service (same UUID) -> fixed by pausing the paired beacon. Second run (forced with `settings put global conduit_pair_force_reverse 1`, cleared after): BLE find 21:58:47, sealed answer + dial + pairing 21:58:49, tunnel on the new key 21:58:50 |
| Arm over Wi-Fi, open-port fallback | `WirelessScrcpyController.armOverWirelessDebugging`: when Wireless debugging is not found and the user pressed Arm, arm 5555 anyway and let the bridge connect verify `ro.serialno` (a failure disarms and says so) | After the re-pair (phone switch revoked) with the Mac behind the router (Bonjour cannot see the phone's Wireless debugging): bridge verified 0.3 s after the click |

Golden values (Rust = Kotlin = independent Python HMAC): pairing advert token slot 1 `61ad728145a300ff`, knock
`e0a93a1e…c935a`. Still open: the QR panel shows "Conduit.ConduitError.Timeout" on expiry (wording), and
`CLAUDE.md`'s Ports line does not yet mention the phone's 90 s reverse pairing listener (wildcard, LAN peers,
knock first): wording proposed to the user, not edited.

### 10.7i Overnight 2026-12-16 -> 17 (built and unit-tested; nothing deployed, nothing committed)

The user was asleep: no Mac redeploy (each new signature asks for Keychain access, and an unanswered
prompt leaves the app "not paired"), no phone installs, grants, settings or commits.

| Piece | Where | Proof |
|---|---|---|
| Candidate racing that survives an impostor (plan 1.2) | `manager.rs` `lan_session`: a LAN winner that fails the handshake is dropped and the rest race again (3 tries per cycle); "paused"/"off" still end the cycle | `lan_failover::an_impostor_that_wins_the_race_does_not_hide_the_phone` (fails on the old code: the impostor won every cycle) |
| Latency harness (plan 2.1) | `media.clock` (Rust codec + transport + FFI `phone_media_clock_us`, Kotlin `MediaWire.METHOD_CLOCK` = `System.nanoTime()/1000`, the surface encoder's time base); Mac `ClockOffset` (7 samples, lowest RTT) + `StreamStats.latencyP50/P95`; mirror only (camera may stamp BOOTTIME) | Swift `clockOffsetPicksTheTightestRoundTrip`, `latencyNeedsTheOffsetAndUsesThePhoneClock`; Rust/Kotlin layout `0807060504030201`. Older phones answer 404: no latency figure, nothing else changes |
| Wireless debugging behind the router | `AdbTlsLocator`: when the tunnel host is on another subnet, resolve the advertised host (`dns-sd -G v4`) and use a private IPv4 on a connected subnet; `ro.serialno` is still checked after connecting | `parsesTheWirelessDebuggingHostAndItsIPv4` |
| Soak (deployed builds) | 22:20-22:50: no tunnel drop, no BLE scan, no re-arm, bridge up, Mac awake | `log show` (read again in the morning) |
| QR expiry wording | `PairingController.qrMessage` ("The QR code expired before the phone paired. Press Retry…") | build only |
| Mac display path (plan 2.7) | already done: decode off the main actor, newest-two picture stream, `DisplayImmediately` | code read |

Open lead (not a finding): Conduit Input was switched off once on 2026-12-16 between 20:55 and 22:07, not by
an app update (a reinstall kept it). `dumpsys settings` keeps no history for the key; its stored default names
the user's developer-options toggler accessibility app, which may rewrite the list.

**Morning checklist (in this order)**
1. Read the overnight soak of the deployed builds (start 22:23 IST: LAN route, bridge up, grants 9/9, Input on):
   `log show --info --start "2026-12-16 22:20" --predicate 'subsystem == "com.conduit.mac" AND (category == "tunnel" OR category == "ble" OR category == "discovery" OR category == "wirelessScrcpy")'`
   and `pmset -g log | grep -E "Sleep|Wake"` (a Mac sleep is not a link drop). Look for: reconnect times, `ble`
   scans only while reconnecting and backing off, `discovery` matches after long idle (stale rotating tag).
   Then `settings get secure enabled_accessibility_services` for Conduit Input.
2. One Release deploy, phone first: `assembleOptimized` with a new `-PconduitVersionCode`, install over the bridge
   (push, hash check, detached `pm install -r`), then `bash scripts/run-macos.sh --release`, copy to
   `/Applications`, open, click **Always Allow** at once.
3. Live checks: a no-adb mirror logs `clock offset measured (error ±N ms)` then `latency p50 … p95 …` in
   `mirror-stats`; the Mac reaches the phone even when a stale address answers first (only visible as no long
   reconnects); after a phone restart behind the router, the Wi-Fi re-arm logs "using the phone's Wi-Fi address
   on this network" (needs the phone on the router's Wi-Fi with Wireless debugging allowed there).
   Locked-phone hint (not seen live yet; the Mac screen was locked overnight, which blocks UI automation): with
   the phone asleep and locked, start the no-adb mirror; at 3 s and 15 s the window should show "Your phone is
   locked…"; read `dumpsys window | grep isKeyguardShowing` meanwhile, then stop the stream.
4. Decisions waiting for the user: commit tonight's work; the `CLAUDE.md` Ports wording for the 90 s reverse
   pairing listener; `CLAUDE.local.md` still describes `Conduit-<peer id>` Bonjour names; the rustino CI fix
   (uncommitted on its `main`); the stray session transcript in the repo root; audio for the no-adb mirror
   (needs the microphone permission); measure-then-tune for plan 2.5 / 2.6 with the new harness.

### 10.7j Phone screen on / off while mirroring (2026-12-23)

Plan, evidence and live results: `docs/design/2026-12-23-screen-power-and-hardening-plan.md`. In short: after scrcpy
darkens the V2437's panel, its "on" leaves the glass black although every readable state says on. A brightness step
held for 0.4 s lights it (`PhoneShellCommand.lightScreen`). **Never send `cmd display power-*` near a sleep or wake:** it
deadlocks in vivo's display code and the watchdog restarts Android's system process. Send every wake, relight and
display power command through `PhoneScreenPower`. This supersedes 10.7h's "scrcpy restores the panel when it exits".

### 10.7k Double-tap while mirroring darkens only the panel (2026-12-24, every phone since 2026-12-28)

**Every phone:** a script on the phone says whether its home screen is in front (`PhoneFront.swift`, `front.rs`);
only then the picture keeps the second click (`scripts/scrcpy-home-click.patch`, `embed/double_click.rs`). A lock from the glass is
undone if no PIN is asked for. Section 1e of the plan below has the table and what was seen. On top of that, for vivo:

vivo's double-tap on the home screen locks the phone and freezes the mirror. While the Mirror runs, Conduit holds that setting
(`vivo_dblclick_to_off_screen`) off and switches only the panel instead, on the glass and in the mirror. A script on the phone
holds the setting and puts it back when its connection ends (`PhoneShellCommand.holdDoubleTap`); `DoubleTapTakeover` starts and
restarts it and keeps the crash record; `MirrorDoubleTap` connects both to `MirrorPanelController`; the mirror's own
double-click comes from `scripts/scrcpy-double-click.patch`. Design, measurements and limits: section 1d of
`docs/design/2026-12-23-screen-power-and-hardening-plan.md`.

### 10.7l Several paired phones on the Mac (2026-12-25)

One client is still one phone: the **phone in use**. The others stay paired and wait in Settings > Pairing.

- **List**: `Helpers/PhoneRoster.swift`, UserDefaults `conduit.pairing.phones`, no secrets: name, peer id, USB serial
  (only from a session proven over the cable), `serialNo` (`ro.serialno` read through the phone's own bridge), LAN
  host, last use, Wi-Fi arm state.
  Saved through `PhoneRosterStore`, never under a lock: writing UserDefaults while a view update waits for the same
  lock froze the app (2026-12-25).
- **Keys**: `Helpers/PhoneVault.swift` + `KeychainItems.swift`. All keys are in **one** Keychain item, written in turn
  to `phones-a` and `phones-b` (new one written and read back before the old one goes). One item because macOS asks
  once per item after every new build of an app without an Apple team; with one item per phone each switch waited for
  that question. `paired-device` stays as a copy of the phone in use for older builds and `rtt_probe`; its comment
  holds a tag, so a copy an older build wrote is noticed and wins. Items `phone:<peer id>` are from a build of a few
  hours and are only read when the one item lacks that phone.
- **Cable**: `crates/conduit-ffi/src/phones.rs` gives the Mac the core's `usb_gate` (`forPairedPhone`,
  `watchUsbCable`, `setUsbPhonePolicy`). `PhoneRoster.addressable` decides which serial adb may use: never a phone
  that is or could be another one. A stranger's refused key no longer replaces the pairing.
- **Pairing**: plugging in a new phone adds it and leaves the phone in use alone. QR and code pairing add it and
  switch to it. A phone with the same USB serial is the same phone; with only the same name, the user is asked.
- **Switching** (`PairingController.switchPhone`, `AppDelegate.leavePhone`): asks if windows, PC Mode, a recording or a
  transfer would end, closes them the normal way so the phone gets its settings back, ejects the Finder volume, closes
  the bridge without disarming 5555, then loads the other key and builds a new client. If anything will not end, the
  Mac stays on the old phone.
- **Unpair** removes one phone. When it was the phone in use, the one used last takes over.
- **Wrong phone at the address**: on a phone's hotspot, or behind a router one of them feeds, that phone answers for
  the one in use and refuses the key. The core leaves such an address alone for 30 s, doubling to 15 min, also when
  the phone has locked the computer out and only hangs up (`lan_sessions`).
- Not built: switching by itself, renaming, a switcher in the menu or the pill.

### 10.7m Other phones than the vivo (2026-12-25)

- **Broken video chip** (Galaxy J6, ArrowOS 11: the codec service may not open `/dev/m2m1shot_scaler1`, so both
  hardware encoders fail on the first frame). Found by the failure, never by the model: the second
  `Capture/encoding error` within 15 s of the start ends that try, the phone is asked for its encoders and the next try
  uses Android's own H.264 encoder: at most 1024 pixels and 60 fps for the phone's screen and the camera, 1280 and 30
  for PC Mode and app windows (measured while swiping: 1024 at 60 gives mostly 28-30 fps, 1280 at 30 gives 16-20).
  Remembered per phone for 30 days, and forgotten only when that encoder is missing or fails itself. Mac:
  `Helpers/SoftwareEncoder.swift`, `ScrcpySessionManager`. Linux: `conduit-mirror/src/encoder.rs`,
  `EndReason::EncoderFailed`, `embed/session.rs`.
- **The camera on that J6 doesn't work with Conduit** (2026-12-26): its driver fails on a stream meant for a video encoder
  (`RECORDING_STREAM_BUF ... abnormal value [size=0]`) and never hands out a picture, and scrcpy's camera needs Android 12.
  Tried without success: Android's own encoder, and a preview stream beside the recorded one. Not tried: drawing the
  preview into the encoder with OpenGL. The page stays on "Starting" until it is cancelled; a time limit was written but not
  kept, as it would run on every phone and no healthy one was there to prove it on.
- **PC Mode before Android 13** (J6, Android 11, live on Linux): the companion may not open other apps on scrcpy's display
  ("Permission Denial"). Then the computer starts them itself with `--windowingMode 5` and sets their place with
  `task resize`. An app that is already open on the phone comes over full screen and can't become a window: it is left as
  it is, and a note says so. ArrowOS' Clock leaves the window when its size changes: it asks for a permission again, and
  Android 11 shows that question on the phone's own screen only.
- **No Opus encoder** (J6: only AAC and FLAC): scrcpy's server ends with "Failed to initialize audio/opus", which ended every
  mirror over Wi-Fi. Both apps notice it and go on with uncompressed sound (AAC in the Mac's recordings).
- **Developer options by themselves**: PC Mode also sets `force_resizable_activities` for its duration and puts it back
  with the other two. Phones older than Android 12 do not know `set-ignore-orientation-request`; that is no error.
- **Android 11**: `Ranking.isConversation` (Android 12) crashed the companion on every start. Lint `NewApi` is fatal in
  release builds since then, and a call a phone does not have fails that one request instead of the app.
- **PC Mode on Android 11** (tried on the J6): the three developer settings count at once, without a restart. Free
  windows, tiling and the taskbar work, and all three are back to their old values afterwards. Its window list says
  `Stack id=` where newer ones say `RootTask id=`; the real output is a fixture both apps test with
  (`Fixtures/Android11/pcmode-tasks.txt`). Until the first click on the desktop, keys go to the phone's own screen.
- **Picture and sound starting together** (any phone over Wi-Fi; `scripts/scrcpy-session-server.patch`) had two faults.
  scrcpy copies its server to one fixed file and the server deletes it once it runs: now each session has its own. And
  scrcpy seeds its session number with the clock alone, in microseconds: the two start 1 to 70 microseconds apart, drew
  the same number in 3 of 7 starts, and then each took the other's connection ("Server connection failed", "stream
  disabled due to connection error"). It comes from `getentropy` now; 14 of 14 pairs and 6 of 6 starts from the app since.
  The Linux engine draws its number at random already. A session closed before its server ran leaves its file: the Mac app sweeps
  files that arrived more than five minutes ago (`LeftoverServerFiles`), the Linux engine removes its own.
- **Closing the mirror while its sound starts** crashed the Mac app on any phone over Wi-Fi: `stop()` told of a change
  each time, and the sound asked for a stop on each change. A start is now called off once (`callOff`).
- **"Set up everything" was dead below Android 14**: `appops get ... TURN_SCREEN_ON` ends with an error there (on stderr),
  one failed check emptied the whole list, and Settings said "Phone offline" beside a connected phone. Now each check
  counts for itself, and only what that Android version knows is asked for (`PhoneSetup.needed(sdk:)`): notifications
  need 33, nearby devices 31, all files 30. The automatic set-up after a USB pairing uses the same code.
- **The phone behind the router** (2026-12-25): with "find the phone behind a router" on, the hops behind the Mac's
  router were offered the key of whatever phone was in use. When that way out is another paired phone sharing its
  internet, it counts a wrong key each time the phone in use drops, and locks the Mac out after five. With several
  phones only the one known to be there is now looked for there (`LanEndpointHelpers.hopsForPhone`,
  `conduit.lan.phoneBehindRouter`). A phone never reached there before is still found over USB, Bonjour and Bluetooth.
- **Xiaomi, Redmi, POCO: autostart** (POCO M3, MIUI 14): without MIUI's "Autostart" the phone app stays closed after an
  update (`AutoStartManagerService: Reject service`, `MY_PACKAGE_REPLACED` not delivered), and the same goes for a
  restart, until someone opens it. The set-up list has "Start by itself" on those phones: app-op 10008, readable and
  settable over adb, read back as allowed on the POCO.
- **Linux: its own scrcpy-server** (`conduit-mirror/src/install.rs`, `linux/scripts/fetch-scrcpy-server.sh`): the mirror
  and PC Mode no longer need scrcpy installed. An installed one the engine knows (4.0 to 5.2) still comes first; 5.2 was
  checked against its source, not with a phone. App Windows and the camera need the program itself. The COPR named in the README
  before (`zeno/scrcpy`) does not exist.
- **Remote PC on the Mac** (`RemotePcController`, `RemotePcInput`, `RemotePcScreen`, `RemotePcPanel`; rules in
  `Helpers/RemotePc.swift`): the phone's "Control PC" page now works with a Mac. The wire is unchanged. The Mac reads the
  phone's Ctrl as Command, Alt as Option and Super as Control, so older phone apps' shortcuts work too; the new caps bit
  `MAC_KEYS` (128) only makes a newer phone app label its keys for a Mac. Off by default and allowed per phone (peer id).
  Input never visits the main thread and is never logged. Buttons and keys the phone holds are released on Stop, on
  close, when the session ends or is replaced, when a message was dropped, and when Conduit quits. Shortcuts name places on a US
  keyboard: on another layout a letter can differ; typed text does not.
- **Another paired phone's hotspot**: with the phone in use away, the Mac tried the gateway with its key. The phone
  that is the gateway counts each wrong key and doubles its lockout up to 15 minutes, so after switching back it refused
  the right key too. The gateway is no longer tried where another paired phone was seen last, unless this phone
  advertises itself there or was there itself (`buildCandidates(otherPhoneHosts:)`; Linux `other_phones`, which knew
  only phones that advertise themselves). Tried on the Mac with an away phone in use, after a switch and at app start:
  nothing is sent to the hotspot, and switching back connects at once. Linux: unit tests only. Known limit: the rule
  goes by the address the other phone had last. Hotspots get a new one now and then; until that phone has connected
  once under it, one wrong key per try can still reach it (`leave_alone` spaces them out).
- **The phone set-up list** in Settings showed the previous phone's answers after a switch; it now clears and checks again
  whenever the phone changes.
- **Sound on Android 11** works, but starts only while the phone is unlocked (scrcpy has to open a shell window for a
  moment). The Mac says so after three tries; that message has only been seen in tests.

### 10.7n One flow, two looks (2026-12-25)

The user's Mac app is the model for both apps: layout, order, text and the Pixel look. The only choice on top is
**Pixel** (default) or **Liquid Glass**, with a slider from Clear to Tinted (Settings > Wallpaper & Style).

- **Mac**: `Helpers/Look.swift` (rules and limits), `UI/PixelTheme/LookStore.swift`, `PixelSurface.swift` (every card,
  button and pill), `PanelSurface.swift` (toasts and small panels). macOS 26 and later use Apple's glass, older ones a
  blur (never run on one). Reduce Transparency always shows Pixel. Solid on purpose: PC Mode, video and QR windows,
  sheets, popovers, small chips. How clear it may get depends on what the system lets through; measured on macOS 27
  over pure white and pure black, dark and light (`GlassBackdrop`), so text keeps 4.5:1.
- **Keychain question**: every newly built app without an Apple team makes macOS ask for the password once. Until it is
  answered Conduit cannot read its pairing; it says so now instead of "No phone paired"
  (`PairingController.isWaitingForKeychain`).
- **Linux**: pages rebuilt after the Mac's from `design/widgets/pixel.rs`; `design/glass.rs` holds the look and the
  slider, the `PIXEL` part of `design/css.rs` the Mac's sizes, `ui/home/layout.rs` the Mac's Home layouts with the same
  test cases. New: Activity page, Settings in its own window. Old controls moved into the row and card menus.
- **Now Playing colours on Linux**: `ui/now_playing/store.rs` decodes the picture once; while the theme follows Now
  Playing, `design/picture.rs` lays its colours behind every window and `theme/seed.rs` gives the theme its colour,
  both at the same moment. An app that hands Android no picture (YouTube with a video in front) has none to follow.
- The second Linux look (`design::mac`, `ui/mac`, `CONDUIT_UI=mac`) is switched off and not developed further.

### 10.7o The same features on both (2026-12-25)

What each app had alone is now in the other; `docs/linux/STATUS.md` lists the Linux side feature by feature, with what
was never tried on a real phone. When it was written nothing in this part had run against a phone; what has since is in
15.3 (Linux).

New on the Mac:

- **Search (⌘K)**: `Helpers/CommandSearch.swift` (what there is, what fits now, ranking), `CommandCenter.swift`,
  `UI/CommandBarView.swift`. Every app shortcut must be reachable there (test `everyAppActionIsReachable`), and every
  part of Settings is a `SettingsPart`.
- **Recent Clips**: `Helpers/ClipHistory.swift`, `RecentClips.swift`, `UI/RecentClipsSheet.swift`. 20 clips, 16 MB, one
  hour, memory only; gone when the Mac locks, the phone changes or Conduit quits. Concealed pasteboard items are never
  kept; codes and what looks like a password are shown hidden.
- **Game Mode and controllers**: `Scrcpy/ScrcpyInput.swift` (rules), `GameModeController.swift`, `UI/GameModeViews.swift`.
  scrcpy decides about devices when it starts, so the switch reopens the Mirror in place
  (`ScrcpySessionManager.restart`). Left ⌘ frees the pointer. A phone that refuses such devices gets the window again
  without them. Only the front window passes on controller buttons (`SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS=0`).
- **Stream numbers** (off by default): `StreamMeterController.swift`, `Helpers/{StreamMeter,LineTerminal}.swift`. Frames
  as scrcpy counts them (it gets a pseudo-terminal, or its output comes in blocks), bits from macOS `nettop`.

- **Apps**: details with version, size and permissions, Force Stop, Clear Cache, pins, sorting, an app in landscape or in
  PC Mode (`UI/AppsView.swift`, `UI/AppDetailsSheet.swift`). Clearing only the cache needs Android 14: older phones
  ignore the option and would wipe the app's data, so both apps read `ro.build.version.sdk` from that phone first.
- **Alerts**: search, filters, muting an app, clearing one app's, earlier alerts of this session (`UI/AlertsTools.swift`, memory only).
- **Files**: several at once, tiles, small pictures, whole folders both ways, dragging out to Finder, Quick Look
  (`Files/`, `UI/Files/`, `Helpers/PhoneFileCopier.swift`). A download cancelled at its first step leaves no file
  (`conduit-vfs/src/transfer.rs`).
- **Several phones**: rename, pair again, switch from Home, the menu bar or ⌘P, and an offer of another phone 8 s after
  the one in use is gone; "Switch Automatically" is off by default (`Helpers/PhoneSwitching.swift`,
  `PhoneSwitchController.swift`). `PhoneLinks` tells which paired phone a Bonjour tag belongs to; it holds derived tags
  only and never reads the Keychain itself.
- **Settings**: a search field, interface font, "This Mac" (what is installed and what is missing), own paths for adb and
  scrcpy (`Helpers/{SettingsSearch,ToolPath,MacHealth}.swift`), call alerts.
- **Recording the Mirror** and "Start When I Open Mirror" (`ScreenRecordingController.swift`,
  `Helpers/ScreenRecording.swift`): scrcpy writes the file, so a running Mirror opens again when a recording begins and
  ends. Not with Flex Display, whose apps end with it. Camera quality: `Scrcpy/CameraQuality.swift`.
- **PC Mode** (`PcModeExtras.swift` owns what has no button on the taskbar): window switcher with pictures
  (`PcModeSwitcherController`, `PcModeWindowPictures`; the pictures need Screen Recording, without it there are icons),
  calendar, list of shortcuts, volume and brightness bars (`PcModeLevelController`), swipes on the taskbar
  (`Helpers/TrackpadSwipe`). Wallpapers, app groups and recent apps: `Helpers/PcModeDesktop.swift`. The phone app draws the
  wallpaper and remembers one look for one display id, so a look for a display that does not exist brings its first
  picture back. The groups go by words in the app's name, the same list as in the Linux app (`desktop_model.rs`): change
  both. No icons on the desktop and no Game Mode there, see the plan's table for why.
- **Calls**: a panel with Answer and Decline while the phone rings, also with the window closed. After the answer it stays with the
  clock and the call's buttons until the call ends or the user closes it (`CallToastController.swift`, 10.7v), and says who calls (10.7u).
- **PC Mode's Quick Settings**: sliders for media volume and brightness (`PcModeLevelController.swift`, shared with the
  level bars). Wi-Fi and Airplane mode are refused while the Mac is on the phone's hotspot.
- **Files**: the media tabs load on while scrolling, and the phone comes back in Finder after a dropped connection
  (`MountManager.swift`).
- **Choices that stay**: size, rate and the other mirror and camera options (`Scrcpy/SavedChoices.swift`). The camera's
  light is not one of them: it would come on by itself at the next start.
- **Wireless scrcpy** says what it is doing and what is missing (`Helpers/WirelessScrcpyStatus.swift`).
- **A question outlives the phone it was asked about.** Every open or save panel and every alert about a phone compares the
  phone in use before and after (`FileBrowserStore.phoneGeneration`, `pairedPeerId`). Modal alerts open with
  `RunLoop.main.perform`, not from a Task: `runModal` there stops all other main-actor work until it closes.
- `PixelPalette.accent` is for icons, dots and lines on a plain surface: the light theme's `primaryContainer` is a pale fill.

New on Linux, all after the Mac's code: finding, pairing and arming by itself (`auto_pair.rs`, `by_bluetooth.rs`,
`behind_router.rs`, `scrcpy_ui/wireless.rs`); the phone's sound without a mirror (`features/phone_sound`); transfers
(`features/transfers`, `ui/transfers`); the panel lit again and the double-tap (`mirror/{panel,double_tap}.rs`); one-click
phone setup (`conduit-scrcpy::shell::phone_setup`), which also runs once after a pairing over the cable, without silent
capture and remote input; tray, alert buttons, theme files and the Mac's defaults; the screen for Control PC on GNOME,
KDE and X11 (`features/remote_pc/view.rs`, `video/desktop_feed.rs`, `conduit-platform::remote_input::screencast`).
Its pointer and keyboard go through the desktop's own remote control on GNOME and KDE (`features/remote_pc/control.rs`,
`conduit-platform::remote_input::{portal,remote_desktop}`), only where Wayland virtual input, `/dev/uinput` and ydotool are
all missing. One question covers pointer, keyboard and screen; the token is forgotten when the switch goes off. Whatever
the phone holds down is let go when control ends.
The search lists every command, every part of Settings and the other phones (`ui/commands/search.rs`, test
`every_app_action_is_reachable`); every shortcut can be changed, also Search Everything and Game Mode, and the fixed keys,
tooltips and lists follow. Focus Search and Refresh act on the page in front (`ui/page_keys.rs`): a page registers what
they do and has no key of its own. A new screenshot is a card in the window while that is in front, else a notification;
Save goes to the Desktop. One-time codes are drawn as they came, as on the Mac, and masked under Privacy Blur.
"Hide Sensitive Apps" also holds for what is listed already: whatever came in while it was off is covered at once, and the
phone's list, read again, opens what need not be hidden (`features/notifications/shelf.rs`). Only the phone knows which
apps are meant, so earlier alerts that were never checked are forgotten.
A camera recording has the phone's microphone where adb reaches the phone (`mirror/{shaped_camera,env}.rs`,
`wireless_video/recorder.rs`): picture and sound come from two clocks, and the sound is moved to fit the picture.
Switching phones first asks what it would end (`ui/phones.rs::what_ends`); an automatic switch happens only when nothing
runs. Messages go through `Toasts::tell`: in the window while that is in front, else a desktop notification.
The Mirror, Camera and PC Mode cards are the Mac's as well (`mirror/page.rs`, `mirror/window_rows.rs`): largest size, Auto
FPS, rotation lock, Flex Display, Always on Top, Borderless, camera shape, quality and a camera that turns with the phone.

A desktop's yes for screen or control (the portal's restore token) is good for one use: asking uses it up, and the answer
brings the next. So a session that is stopped while it asks still waits up to 2 s for that answer
(`control.rs::answered`, `view.rs::until_restored`).

On both: PC Mode's journal also holds that adaptive brightness was on, noted before the first brightness set by hand,
so it comes back after a crash or a pulled cable too (`FreeformSettingsGuard`, `guard.rs`). A notification of an app that
is newer than PC Mode's app list asks the phone before it says that the app has no window.
On Linux a hidden window is looked at again every 2 minutes (`mirror/controller.rs::unseen`): what is recorded, or about to
be, goes on, and what only waited for the window ends.
The Fedora and Arch packages build their tests apart from the app, without link-time optimisation: with it, the test
program needs more memory than GitHub's machines have (16 GB).

**Desktop icons in the Mac's PC Mode** (2026-12-26). The phone app keeps and draws them on its desktop activity, so the
phone's windows lie above them (`DesktopIcons.kt` pure, `DesktopIconStore.kt`, `DesktopIconLayer.kt`). The Mac talks to
it with one ordered broadcast, `…action.DESKTOP_ICONS` (`android.permission.DUMP`, so only adb can send it), with the
extras `do` (show, hide, replace, add, remove, windows), `display`, `packages`, `windows`; the answer comes back in what
`am broadcast` prints (`icons:…`). No answer means an older phone app, and the switch is greyed out. An empty extra is
lost in the phone's shell, so an empty list is sent as `none`. Linux never asks and draws its own.

**What only Conduit's own scrcpy can do on the Mac** is looked up in the binary, by a text of the patch
(`ScrcpySessionManager.locateScrcpy`): screen power, double click, a server file per session, picture delay, Game Mode
while it runs, the true mouse. `release.yml` checks that all of them are there. With another scrcpy those switches are hidden or say why.
- *Picture delay* (`scripts/scrcpy-picture-delay.patch`, only with `CONDUIT_PICTURE_DELAY` set): one line a second with
  how much later than the best ones pictures came, measured like `LinkMonitor` on Linux. `LinkAdapt` and `LinkFollower`
  (`Scrcpy/LinkQuality.swift`) are the port of `embed/adapt.rs` and `lighter`; keep the numbers equal. Off by default:
  every step opens the window again.
- *Game Mode while it runs* (`scripts/scrcpy-game-mode.patch`): SIGINFO on, SIGWINCH off, both ignored by a client
  without it. Only where the window's keyboard is a UHID device already: a phone that refuses such devices ends scrcpy,
  and PC Mode's apps with it. In PC Mode and Flex Display from Android 15 on, as before the mouse would move on the
  phone's own screen.
- *True Mouse / Mouse Instead of Touch* (`scripts/scrcpy-true-mouse.patch`, `TrueMouseController`, `TrueMouseHelper`,
  `Helpers/{TrueMouse,PipedProcess}`): the Linux app's helper on the phone, the same jar. The client writes its 24-byte
  records to a named pipe that is the input of our `adb shell`. The pipe gets the name in `CONDUIT_TRUE_MOUSE` only when
  the helper has said `ready`, so the client needs no other signal. A press and its release always go the same way, and
  whatever goes wrong leaves the mouse with scrcpy. Off by default, and unlike on Linux it can be switched while a
  window is open.
  Tried in PC Mode on the V2437 (2026-12-26): selecting text, and letting go beside the picture. Not yet, each fixed after a review: Shift+right-click with
  Shift let go first; a click on the black bars in full screen; Flex Display with a rotation lock (stays touch); the switch off and on after
  the helper was lost; no message about the mouse when only the cable was pulled.
  2026-12-27: the V2437 refused every event of the helper (run by hand on its own screen it ended with 5), because the
  pointer had no id: a new `PointerProperties` has -1. `Main.java` sets 0 now, and dragging
  selects text in the Mirror and in PC Mode (tried on the Mac; Linux has the same jar, not tried yet). The helper's
  exit codes are in `Main.java`: 2 could not start, 3 a wrong record, 4 the display is gone, 5 the phone refused.

**The released Mac app has that scrcpy inside.** `scripts/build-scrcpy.sh --standalone` links SDL, FFmpeg (LGPL), dav1d
and libusb statically with scrcpy's own dependency scripts (sources pinned by SHA-256) and fails if the result needs a
library outside macOS. `release.yml` builds it on an Apple silicon and on an Intel runner and joins the two. Local builds
(`run-macos.sh`) still link Homebrew's libraries.

**PC Mode's shortcuts on Linux** go through `pcmode/keys.rs::meaning`: first the user's own from Settings, then the fixed
table. The window has to do that itself, as it holds off the desktop's shortcuts, and with them the portal's.

### 10.7p Onboarding (2026-12-27)

Goal: from the download to a paired phone with one click, on the Mac and on Linux. Measured with a Samsung J6 (Android 11) that
had no Conduit: one click, installed, paired and connected a few seconds later, 5 of 5 automatic grants in place. The Linux guide
was clicked through on Fedora 44 (ARM) with a pretend adb, `linux/scripts/pretend-phone/run.sh
linux/scripts/pretend-phone/guide.py` (21 checks, Home only: its copy in Settings was not looked at); all packages were built by a trial run
of `release.yml` that published nothing, and none was installed on a real x86-64 PC yet. **A POCO M3
(Android 12, MIUI 14) without Conduit was set up from Fedora by hand: one click, connected 14 s later, 6 of 7 grants.**
What that run found: Android's `content` tool takes 2.6 to 5.2 s on that phone and was cut off after 5 (now
`hooks.rs` `ASK_COMPANION`, 12 s), and a phone that was just paired refuses for a moment, which Linux called "isn't
running on the phone" (now `StateData::just_paired`).
A second run on that phone started with USB debugging off and the computer not allowed: 114 s from the first window to
everything ready, most of it finding the switch, about 12 s from the click on Install to connected. Xiaomi's two extra
switches were on; a Xiaomi phone with them off was never tried. What that run found: nobody had asked for the camera, which
is now the grant `camera`, with a question of its own on the card.

| Part | Where | How |
|---|---|---|
| Guide on Home until a phone is paired | `ConduitHelpers/FirstSteps.swift` (pure: three steps, exactly one is "now"), `UI/Home/FirstStepsView.swift`, `FirstStepsController.swift` | Replaces the dashboard and the Pair/Connect buttons. The Workspace opens by itself on a start by hand while nothing is paired, never at login (`AppDelegate.connectIfPaired`) |
| What the plugged-in phone still needs | `usb_watch.rs` `NewPhone` / `new_phone`, FFI `NewUsbPhone`, `UsbPhoneWatcher.subscribe_new_phone` | Beside `UsbPresence`, which stays the only judge of which phone is *the* phone. "Not installed" only when `pm path` ends with 1 and says nothing; an error or no answer is "checking" |
| Brand's own way to USB debugging | `ConduitHelpers/PhoneMaker.swift`, `UsbMakerWatch` | USB vendor number from IOKit, read only while the guide is on screen. A hint: some makers also sell drives |
| One-click install | `FirstStepsController.installApp` | Rule 2's exception. Asks `adb devices -l` again right before; `install --streaming -r`; then starts the watch afresh, because it stops asking a phone after five answers. Never uninstalls anything |
| Right after pairing, by cable, QR or code | `PhoneReady` / `shell/phone_ready.rs` (rules), `PhoneReadyController` / `ui/phone_ready.rs`, `PhoneReadyCard` | Every feature: ready, needs a yes here (`needsExplicitConsent`), or refused, with the place to tap on the phone. Stays until closed, per phone (`conduit.setup.cards`; `PhoneEntry::setup`). Paired without adb: sets up by itself, once, when a cable first reaches the phone |
| adb inside the app | `scripts/build-adb.sh` (android-tools source, universal, macOS 13, 13 MB), `TunnelModel.locateADB` | An adb already on the Mac comes first. Google's ready-made one may not be passed on. mDNS is off in it |
| Phone app inside the app | `Resources/Conduit-Companion.apk` (`release.yml`; `run-macos.sh` takes `app-optimized.apk` if it is there) | Without it the guide shows the download page's QR code |
| Permanent signing key | `android/app/build.gradle.kts` `published`, `release.yml` | Secrets `ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASSWORD`; the certificate's SHA-256 is pinned in the workflow. A publishing run without them fails |
| Opening it the first time | `scripts/make-open-guide.swift` -> `macos/dmg/How to open Conduit.pdf`, `docs/images/open-conduit.png` | Not notarized (user decision: no Apple Developer account) |

Linux: `linux/crates/conduit-scrcpy/src/first_steps.rs` (logic, words, the install; its tests also run on the Mac),
`conduit-gtk/src/ui/first_steps.rs` (Home in both looks, Settings), `conduit-gtk/src/auto_pair.rs` (`guide`,
`install_app`, `pair_now`). One state more than the Mac: `NewUsbPhone::NoAccess`, when the udev rules are missing. The
packages bring the phone app as `/usr/share/conduit/Conduit-Companion.apk`, always optional: `CONDUIT_PHONE_APK`
(PKGBUILD), `linux/target/dist/` (Debian), `--define "phone_app …"` (Fedora). The AppImage names its own copy with
`CONDUIT_PHONE_APP`, because its `/usr/share` leads through `/tmp`. The card after
pairing: `linux/scripts/pretend-phone/ready.py` clicks through it. MIUI allows autostart (op 10008) by default and Android
drops an entry that goes back to its default, so one `appops set … allow` read back as "No operations." and counted as
refused; it is set twice now. After a restart of the phone it may read like that again (not tried).
scrcpy: the Fedora and Debian packages bring scrcpy's own x86-64 build (`fetch-scrcpy-client.sh`, pinned) in
`/usr/lib/conduit/scrcpy`; `caps.rs` `find_scrcpy` takes that copy before the system's. Nobody is asked for a path.

To see it as a new user without unpairing: copy the built app, change `CFBundleIdentifier` in the copy, sign it again. It then
has its own settings and its own Keychain item (`SessionSecretStore.defaultService` follows the bundle identifier).
`conduit.tools.adbPath` in its defaults can point at a script that plays a phone. Quit the real Conduit before plugging a
real phone in for this, or both pair with it.

### 10.7q Every Android phone (2026-12-28)

Goal (user): Android 9 and newer, every maker, stock and custom ROMs, nothing tied to one phone. The rule behind all of it:
**before adb gets in, that maker's own words; after that the phone is asked, never guessed from its brand; a switch in the way is
named and its page opened on the phone; Conduit goes on by itself once it is on.**

| Part | Where | How |
|---|---|---|
| Makers' words | `PhoneMaker.swift`, `phone_maker.rs`, `MakersSaver.kt` | 19 makers, else sentences that fit any phone. `scripts/tests/test_phone_makers.py` keeps the three alike. ASUS counts by name only: its USB number is also in its laptops' keyboards |
| A refused install | `FirstSteps.swift`, `first_steps.rs` | Goes by adb's answer. MIUI's two switches are read (`persist.security.adbinstall`, `…adbinput`), Developer options opened on the phone, looked at again for up to ten minutes, then installed. No switch to read: that maker's sentence, or the code to scan |
| The maker's own battery saver | `MakersSaver.kt`, phone app › Setup "Keep Conduit running" | No permission tells whether it will close Conduit, so the user says "Done". Shown only if that maker's app is on the phone |
| Android 9 | `ChaChaPoly` (`AeadSession.kt`), `LinkResilience.kt`, `AndroidVfsBackend.kt`, `MediaStoreBridge.kt` | What kept it from connecting: 9 hands out a socket's own descriptor, not a duplicate, and closing it ended the connection. Files need the old storage permission (grant `storage`, below 11) |
| What scrcpy needs | `ScrcpyNeeds.swift`, `needs.rs` | Own displays (PC Mode, App Windows, Flex Display) 10, sound 11, camera 12. Below 12 the camera comes through the phone app |
| Quick settings | `PhoneSystemControls.swift`, `shell.rs` (`by_sdk!`) | The phone's own `ro.build.version.sdk` picks the command in the shell line. A command it doesn't have is a sentence, not adb's words. Table below |
| Clicks refused | `ScrcpyNotice.inputRefused`, `output.rs` `refuses_input` | scrcpy says so only in its log: now a message, once for each window. Tested with scrcpy's own line, not seen on a phone that refuses |
| Photo handoff | `is_capture_folder` (`handoff.rs`), `HandoffCodec.isCaptureFolder` | `Camera`, `Screenshot…`, `OpenCamera` and the camera standard's folders (`100ANDRO`). Both ends must agree: an older computer app ignores photos from the new folders |
| Wireless debugging | `WirelessScrcpyStatus.cableOnly`, `StatusInputs::cable_only`, `AdbWifiKeeper.kt` | Android 9 and 10 have none: the texts name the cable |
| Phones that fold | `lightScreen`, `light_screen` | One of the two panels is always off: only all of them off is dark. Not tried on such a phone |

**Tried on simulated phones** (Google's plain images, the whole way of a new user with the Mac app: install, pair, "Allow both",
connected): 9 to 17, all nine. Refused install: a simulated 10 and 13 that answer like a Xiaomi. scrcpy in every mode: 12 to 17, and
11 without the camera (an app on its own display looked at).
The images of 9 and 10 have only a test encoder that stops, so **Mirror on Android 9 and 10 and the camera's picture on 9 to 11 were not seen**.
No maker's software was tried this way: the brand words rest on research, apart from the vivo, the Samsung J6 and the POCO.

**A broken screen.** Mirror needs only the cable and that the phone allowed this computer, not a running phone app. Tried on
simulated 11, 13, 15 and 16: a phone with a PIN, restarted and not touched, shows its picture, wakes on a click and opens when the PIN
is typed (real key events through scrcpy on 15 and 16). On 16 the PIN page is black in the stream itself (0.00 of the picture lit;
on 15 all of it), on 17 in a screenshot, so Conduit says what to type (`PhoneFront.asksForPin`, once for each mirror and after a
click that woke the phone; it also opens the PIN page). Makers' own lock screens were not looked at.
A phone that is not paired and still waits for its first PIN can't run the phone app, so pairing fails: the guide's last step
then says so, shows the phone's screen on a click and pairs by itself once it is open (`FirstSteps.Work.waitsForPin`,
`AutoConnectController.waitForPin`, `auto_pair.rs` `wait_for_pin`; asked with `am get-started-user-state 0`). Rule 2 holds: it is
the one phone on USB, with the phone app. Android hides the phone app before the first PIN, so the core answers "unsupported", which
the guide took for a too old phone app: both answers now ask for the PIN. Seen from start to end through the Mac app on a simulated
16 (install, PIN typed on the shown screen, paired by itself 17 s later); on Linux with the pretend phone (`guide.py`), which shows
no picture. The guide has a part for broken screens, `FirstSteps.brokenCases`, with what can't
work: a dark phone that never allowed this computer. Android 11+ forgets a computer after 7 days without it (read in the Settings app
of 11 to 17).

**The 7 days** (user decision, 2026-12-28): Conduit offers to switch them off, "Keep this computer allowed" (`StaysAllowed.swift`,
`shell/stays_allowed.rs`): on the card after a pairing, and as a switch in both directions in Settings › Set up your phone. It writes
`adb_allowed_connection_time`, `0` or `604800000`, and reads it back. On simulated 16 and 17 those are the values Android's own
switch, Disable adb authorization timeout, writes and follows; on 11 to 15 they were written and read back, but the switch was not
looked at. It lowers the phone's protection for every computer the phone ever allowed, so it is no `Grant`: neither the automatic
setup nor "Allow both" nor "Set up everything" touches it, and it never counts as left to do. Android 9 and 10 take the setting and
have no such rule, so nothing is offered there. The card and the switch were clicked on Linux with the pretend phone (`ready.py`: on, off
again, a refusal both ways, and a click while Conduit is asking the phone something, which used to be lost); of the Mac app only its commands were run (simulated 10, 11, 13, 15, 16, 17), not the card and the switch themselves. Not seen: a phone
that let a computer in after more than 7 days because of it.

**Quick settings, each switched and read back** on simulated phones with Conduit's own lines (`-`: this Android gives a computer no
way, and Conduit says so):

| Android | Wi-Fi, mobile data, airplane mode, location | Do Not Disturb | Bluetooth | Ringer |
|---|---|---|---|---|
| 9, 10 | yes | - | - (their images have no Bluetooth: `svc bluetooth` not seen) | - |
| 11 | yes (`cmd location` only sets there: read from `location_mode`) | yes | - (refused to the shell) | - |
| 12 | yes | yes | yes, `svc bluetooth` | - |
| 13, 14 | yes | yes | yes | - (takes the command, says nothing, does nothing) |
| 15, 16, 17 | yes | yes | yes | yes |

Where the phone says nothing, the line looks whether it changed. A ring volume of 0 gives "Vibrate" on 11 to 13, but not on 14, and
never "Mute", so it is not used for the ringer.

**Screen off and on** on simulated 9 to 17: off through scrcpy, back when it ends, "still off" noticed, woken from sleep. Android 9 and
10 write the panel's power as a number (`powerMode=0`): `lightScreen` / `light_screen` took a dark panel for a lit one there.

**Arming by itself never closes a window** (Mac and Linux). `adb tcpip` restarts the phone's adbd, which closed the very window the PIN
had been typed in, right after pairing. If that restart is needed and a window of the phone is open, arming by itself now waits until
none is (`WirelessScrcpy.armWaits`, `ArmPlan::waits`); the user's own click does not wait, and a port that is open already is used at once.

**A command that never came back (Mac, all versions).** `Pipe()` is open to every program started meanwhile. The Rust core's `adb
track-devices`, which runs as long as the app, could get a copy of another command's pipe; `ProcessRunner` then waited for its end
for good, past the time limit, and the setup card stayed on "Setting up…" (seen once in the seven runs that got that far, on 15). Now `Pipe.closedToOthers()` everywhere, which leaves
only the moment between making a pipe and closing it to others, and three seconds after a program ended nobody waits for its pipe. Linux makes its pipes private from the start.

**Recording:** scrcpy could crash right at the start (`avformat_new_stream` on a file its low-priority thread had not opened yet).
`scripts/scrcpy-record-start.patch` opens it first. With the timing forced: old 3 of 3 crashed, new 3 of 3 recorded. The Linux
packages bring scrcpy's own unpatched client for App Windows and recordings, so there it can still happen.

Known gaps: SD cards are not shown (`/sdcard` only, rule 8). Apps are removed for the phone's
main user only. The firewall hint on Linux knows ufw and firewalld, and there are no ARM downloads for it. After a new pairing
only the Mac arms Wireless scrcpy without the cable (`away_from_the_cable`, `wireless/auto.rs`). A double-tap on the glass still
locks other brands' phones for a moment, or for good if they ask for a PIN (10.7k). GTK 4.22.5 can crash when a program
reads its windows through accessibility while one is hidden (its root answers for an index past the visible ones); `desk.py` works around it. HarmonyOS 5 and later runs no Android apps, so Conduit
can't work there. Windows: a window manager like AeroSpace seems to put new ones on the screen that has the focus (seen with the
camera window, whose place came out scaled to the other screen); not something Conduit decides.

### 10.7r Files and pictures into the open app (2026-12-28)

Paste (⌘V, Ctrl+V) and drops on the Mirror, PC Mode and app windows bring files and pictures from the computer into the app that is
open on the phone. Before, ⌘V after a screenshot typed the picture's path. Text is pasted as before.

| Step | Where |
|---|---|
| What was copied: files, a picture, or a text that is only a picture's path (Raycast and other screenshot tools copy that) | Mac `Helpers/HandOverSource.swift`; Linux `embed/input.rs` `copied` |
| scrcpy's window tells the app about ⌘V and drops instead of handling them itself | `scripts/scrcpy-hand-over.patch`, `ScrcpySessionManager.onHandOver`; Linux needs no patch |
| A picture goes to the phone's clipboard (PNG, JPEG, WebP up to 8 MB, others converted), everything else to `Download/Conduit` | `HandOverController.swift`; Linux `features/hand_over.rs` |
| The phone hands it to the app in front | the fixed script `handOverScript` / `SCRIPT`, compared by `scripts/tests/test_phone_front.py` |

The script finds the app in front on that display. For a picture it presses the phone's Paste and asks `CompanionStateProvider` whether the
app read it. If not, and for all other files, `GiveActivity` opens the app's own "send to" page with exactly that file. File names travel as
Base64 and never meet the phone's shell; `GiveActivity` hands out nothing outside `Download/Conduit`.

- Android 9 to 11 and older text fields don't take a pasted picture, so there it is always the "send to" page.
- macOS saves a screenshot about five seconds after taking it, when its small preview goes away. A ⌘V before that finds the old clipboard.
  `MacScreenshots.swift` watches for new ones only while a phone window is open; nothing else on the Mac is read.
- APK files are installed after a question. A drop on PC Mode's empty desktop only saves the files.
- Not possible: a second copy of an app or one in a work profile (Android keeps those apart).

### 10.7s Twelve bugs, and pages that explain themselves (2026-12-28)

**Bugs found by reading the code, all fixed:**

| What went wrong | Now |
|---|---|
| Sharing more than 32 files from the phone dropped the rest and said "Sent" | sent in portions, one after the other (`ShareRun.kt`) |
| A share that was interrupted could not go on | the phone waits up to 3 minutes for the link and goes on, or says how many arrived |
| A link gone for a second ended a whole copy | both computers wait up to 60 s and repeat that file (Mac `HandoffController`, Linux `features/patience.rs`) |
| Every app window on Android 10 to 15 reported an error that was none | the harmless answer is recognised |
| The same text copied a second time was not sent | sent again after 5 s |
| A screenshot that was ready later than a newer one never arrived | each is looked after by itself (`ScreenshotObserverBridge.kt`) |
| Settings pages opened by an app were missing in PC Mode's taskbar | names with `$` are accepted; the shell never sees them unquoted |
| Mirror stopped and started at once: nothing happened, nothing was said | the second click waits for the end of the first |
| PC Mode used one phone's app addresses on the next | kept per phone |
| Files with very long names could not be copied | the partial file has a short name (`conduit-vfs` `part_path`) |
| Unpairing over Wi-Fi during PC Mode or with a darkened Mirror left the phone changed | both are ended, and the phone put right, before the bridge closes |
| "Left the screen dark" was remembered once for all phones | per phone (`DarkPanels`, Linux `mirror/dark_panels.rs`) |
| A copy that waited for the phone was listed as failed | its row waits (`TransferHistory::wait` / `settle` in `conduit-vfs`, over the FFI as `vfs_transfer_waits` / `_settled`), and is the same row when it goes on |
| A copy that failed before the phone named the size was listed nowhere | it is, as failed |
| "Save as…" was the one copy that did not wait for the phone | it does (Linux `ui/phonefs/ops.rs`) |
| The phone said nothing while it sent files | a notification with the progress and Cancel (`ShareNotice.kt`) |
| "Clear all" and then Quit within the 5 seconds left the alerts on the phone | Linux tells the phone while it quits (`tell_cleared_now`); the Mac leaves them |
| "Turn off Screen over Wi-Fi" in the menu bar left the switch in Settings on | it always was a pause, until it is turned on again or the phone is plugged in: now it is called that |

**The pages.** One rule: a page shows what can be done now, in everyday words; everything else is one click away.

- **Home**: the phone's name, one line, six tiles. The phone is away: one card with one button (Mac `Helpers/HomePage.swift`, Linux
  `ui/home/face.rs`). A loss under 4 s changes nothing. A tile that can't be used names its next step and turns nothing on.
- **Mirror**: three cards with Start in the head and closed Options. **Settings**: eight groups with a list at the side, every switch once.
- **The bar** always shows words. The pill beside it opens the phone's panel and never disconnects.
- **Clear all** can be undone for 5 seconds; only then is the phone told.
- **Setup card**: lists what needs an answer; what works is one line. "Keep this computer allowed" stays in sight until it is taken or the card is closed.
- **Names**, alike on all apps: Phone screen, PC Mode, Phone camera, Show in Finder / Files, Send and Get, Screen over Wi-Fi (was Wireless scrcpy),
  Pair a phone, Shared clipboard, Let this phone control this Mac / computer. The computers quote the phone's own rows as they are there: Calls,
  Control from the computer (Android's list keeps "Conduit Input"), Wi-Fi. The search (⌘K, Ctrl+K) still finds the old ones. Stored keys and shortcut identifiers did not change.
- **Reach**: names, values and headings for screen readers; Tab reaches everything in the Linux app (GTK's `ListBox` and `FlowBox` keep the key,
  so rows and tiles are widgets of our own there); white on the main button has at least 4.5:1 in every light theme.
- **Click-throughs** of the Linux app against `pretend_phone`: `linux/scripts/pretend-phone/{guide,ready,home,tour}.py` (`home.py` needs `LIMIT=420`).

### 10.7t Alerts, photos and a Mirror that comes by itself (2026-12-29)

- **Alert cards.** The sender's picture with the app's icon on its corner, app name and time, the name, the text. Mac:
  `UI/Toasts/` on one card (`ToastCard.swift`), what it shows is decided in `Helpers/AlertToastPlan.swift`. Linux: `toasts/card.rs`; the
  desktop's own notifications carry the same picture. The app's own buttons always show; Open on phone, Dismiss and ⋯ while the pointer is on it.
- **A click opens the very chat on the phone** (`notif.open`). From Android 10 only an app in front, or one whose accessibility service runs, may
  do that, and Android drops anything else without a word: `NotificationRelayService.mayOpenApps` says so, and the computer opens the app
  over adb. Seen on Android 15: `Background activity launch blocked`.
- **The sender's picture** is asked for when an alert is shown, kept in memory only, and never asked for a hidden alert.
- **Photos** arrive as screenshots do: `HandoffCodec.isHandoffImagePath` takes both folders. Fixed: previews lay on their side (now
  `ImageDecoder`), the size was the unturned one, HEIC and WebP could not be pasted (both computers make a PNG of what is copied: Mac
  `PastablePicture.swift`, Linux `hand_over.rs::for_pasting`), and they were called screenshots.
  Checked on simulated Android 9 to 17 with a photo that has to be turned: there within a second or two, upright, size right. Android 9
  does not list HEIC files. A test has to save as camera apps do (media store, or a file and a scan) and under a new name: on Android 11 a
  file copied by the shell stays "pending" for a long time.
- **"Could not copy image" on a Portrait photo** (V2437, 2026-12-29): the camera saves a quick picture and writes the finished one over it.
  Copy met the change and gave up; Android's file layer can even go on naming the old size meanwhile. `conduit-vfs` `settle.rs` reads again
  for up to 5 s and `picture.rs` knows from the format whether a JPEG, HEIC, PNG or WebP is whole. Imitated on a simulated Android 15: 36 of
  36 whole. A camera that needs longer than the copy still gives the quick picture.
- **Turn on Mirror when app opens** (`conduit.mirror.whenAppOpens`, off by default): once per opening, if the phone's picture can come
  within 3 minutes and nothing of the phone is on screen. Mac `MirrorWhenAppOpens` in `Helpers/ScreenRecording.swift`, Linux `mirror/at_open.rs`.
- **Switch camera** (user wish, 2026-12-29): one button on Home while the camera runs. On the phone it is beside Stop in the "Camera in use"
  banner, which now also shows while scrcpy has the camera; on the computers it is on the Phone camera tile. The computer owns the lens: it
  sends it as the last byte of `surfaces.state` (0: can't be switched now, as while recording), and the phone asks for a lens by name
  (`surfaces.lens`). An older app on either side shows no button. Mac `AppEnvironment.switchCamera(to:)`, Linux `ui/home.rs::switch_camera`.
  scrcpy can't change the lens while it runs: it starts again, on the Mac at the same place (`ScrcpyWindowLocator.place`).
- **The encrypted camera and mirror on phones with Android's own encoder** (`c2.android.avc.encoder`): it refuses to start with
  `KEY_PREPEND_HEADER_TO_SYNC_FRAMES`, so neither ever began. An encoder that refuses is now tried without it, and `StreamHeader`
  (`H264SurfaceEncoder.kt`) puts SPS/PPS before each key picture. Others are set up as before. Seen on simulated Android 11 and 15; both now stream and switch the lens.
  An encoder that breaks before its first picture, or never starts, is followed by the phone's next one (camera and screen). Simulated Android 9
  and 10 have only `c2.android.avc.encoder`, which tells the camera a size of 0 x 0 there, gets pictures of 1 x 1 and breaks: after the last
  encoder the camera's pictures are copied into it (`CopiedPictures.kt`, 720p at most). Real phones record with their video chip.
  A phone with one camera shows that one whatever lens was asked for, and no Switch button appears (`camera.sensors`).
  Tried on simulated Android 9, 10, 11, 12, 13, 14, 15, 16 and 17 (button, both lenses, recording, Stop), on 14 with a back camera only, and with
  scrcpy's camera on 12, 15, 16 and 17. The encrypted screen on 11 and 17; the images of 9 and 10 can't show a screen at all. Real phone: the
  V2437 before this step.
- **The phone's song and copies in macOS's own places** (user wish, 2026-12-29: to see them in the Vorssaint island). Conduit tells macOS, and
  whatever reads macOS shows it: Control Center, media keys, any island app. Nothing is made for one of them.
  - *Song* (`MacNowPlaying.swift`, rule in `Helpers/MacSong.swift`): on by default, switch "Phone's music on this Mac" (Settings › Look). The last player
    that started gets the play key and keeps it while paused, also when a Mac player still plays; it goes back when the song
    leaves. Writing the song again does not take it from another one (tried with two apps). A song nobody
    started stays out, a paused one leaves after 10 minutes, an unreachable phone's at once. macOS hands title and picture to any app that asks.
    macOS asks for the picture off the main thread, so its handler is `@Sendable`. Play/pause sent from the phone's "Control the computer" goes
    to that last player too, which can be the phone's own song.
  - *Copies to the Mac* (`CopyNotice.swift`): a published `Progress` for the file being copied, in bytes, or for the folder it is part of, and
    `com.apple.DownloadFileFinished` once at the end, as browsers do. Such apps name only what lies directly in the folder they watch, normally
    Downloads, and skip what is deeper: a file in Downloads/Conduit shows as "Conduit". Hence the switch "Save straight into Downloads"
    (Settings › Clipboard and files, off by default, `PhoneDownloads.swift`; user decision, 2026-12-29). URL and kind go in with
    `setUserInfoObject` before `publish()`; the units are bytes only with `kind = .file`. Photos and screenshots that come by themselves are
    left out. Copies to the phone have no such place. The phone says "Downloads folder" now, which is true either way.
    While Privacy Blur is on, no file name is told.
  - Checked with the song reader of the installed Vorssaint 3.4.7 and with the download code of its current source, both fed by
    test apps around the real classes. Linux has neither yet (MPRIS would be the song's way).
### 10.7u Who calls, text from pictures, saving photos, black pages (2026-12-29)

- **Who is calling.** The name comes from the phone app's own alert, so it needs Notification access and no new right. Some phones keep it to themselves: see below.
  The phone marks that alert (`FLAG_CALL`, `NotificationFilter.isPhoneCall`: category `call`, ongoing or full screen, from the default dialer or a
  system app) and takes the name of Android 12's call style first (`EXTRA_CALL_PERSON`), else the title. The core decides (`notifications/calls.rs`:
  one line, 64 characters at most, never "Incoming call" or the app's own name) and guesses for older phone apps. No name under Privacy Blur or for a
  hidden app; then it says "Incoming call" as before. In memory only. On Linux the phone app's own alert is not shown beside the call's notice.
  Rung on simulated Android 9 to 17, and with the older phone app on 14: marked while ringing and talking, not when missed.
  **Phones that keep it to themselves (found on the V2437, OriginOS 6, 2026-12-30).** Alerts of vivo's Origin Island, a running call among them, go only to
  listeners built into the phone: `VivoNotificationManagerServiceImpl.isVisibleForListener` answers no for `isSuperXNotification` unless `isSystem`, for posting and for
  `getActiveNotifications` alike. No setting lifts it. The missed call's alert does come. So the phone app has a second switch under Calls, **Who is calling** (off by
  default; user decision 2026-12-30), with Call logs and Contacts: the `PHONE_STATE` broadcast tells the number (twice, the first time without it),
  `PhoneLookup` the name, and `CallAlert.kt` sends an alert like the phone's own (`FLAG_CALL`, key `conduit|call`), so computers need nothing new, older ones
  included. The phone's own alert wins where there is one. After each call that rang for 3 s it is known whether the phone said it (`alertSaysIt`); the switch hides
  where it did. No brand is named in the code. Neither permission is granted automatically over adb. In memory only, for as long as the call lasts.
  Rung on simulated phones whose phone app says nothing: saved name, plain number, without Contacts, no name left after the call, and none twice where the phone says it. Android's own
  questions were refused and allowed on 16, installed as a download. Not tried: a hidden number (unit test only), two SIMs.
- **Copy text** from a new photo or screenshot (Mac only): macOS reads it on this Mac (`Helpers/PictureText.swift`, Vision). The button shows only when the
  whole picture has text in it (about 20 ms to find out; the preview is too small to tell). The first reading after an update takes up to half
  a minute while macOS prepares, then 0.15 s. Also in Activity. Linux has no reader of its own; `tesseract` would be a new dependency.
- **Save new photos and screenshots by itself** (off by default): each one also goes into Pictures/Conduit, as it is, one after the other. The same name and
  size counts as there already; another picture of that name gets a number; nothing is ever replaced or deleted. Cut off by a lost connection: fetched when
  the phone is back, unless Conduit was closed meanwhile. Only pictures, and only those taken while the phone is connected: it tells of no
  others. Mac `PictureKeeper.swift`, Linux `features/handoff.rs::keep_picture`. It shows no progress and is in no list of transfers (`vfs_download_quietly`).
  The Mac's own code against the phone app on simulated Android 9 to 17: two photos and a screenshot, then a 52 MB photo cut off in the middle; all
  whole, nothing half left behind. A test's file needs a fresh date (the phone tells of nothing older than the question), and on 11 `is_pending` set to 0.
- **A black Mirror explains itself.** Banks and password managers keep their pages off other screens. The watch script (10.7k) says `HIDDEN` when the window
  in front has `SECURE` in its `fl=` line, and both computers say so once for each Mirror. Which app it is stays on the phone.
  From Android 12 on only: with a test app, scrcpy's picture was whole on 11 and black on 12, 13 and 17. The script was right on simulated 9 to 17. Not covered: PC Mode,
  app windows, and the Mirror over the encrypted link without adb.
- **Open, not built: login codes.** From Android 15 the system hands apps like Conduit "Sensitive notification content hidden" in place of an
  alert with a login code (seen on a simulated Android 15). `appops set com.conduit.companion RECEIVE_SENSITIVE_NOTIFICATIONS allow` and then
  switching Notification access off and on lifts it. It lowers a protection of the phone: the user has to decide.

### 10.7v Working a running call, selecting files with the mouse (2026-12-30)

- **The panel stays after the answer** for a call that rang here, wherever it was answered; one the user closed stays closed for that call. Outgoing
  calls show on Home and in the menu only. Clock: the phone's start time if it is within a day of the computer's.
- **Core** (`conduit-protocol/src/calls.rs`, golden bytes shared with Kotlin in `testdata/calls.hex`): `call.controls`, `call.command`, push
  `telemetry.call_controls`: what the phone can do with this call, and how it stands. An older phone app answers 404 and the panel shows only End.
- **Phone, with nothing more allowed:** mute on every Android from 9 on (`AudioManager`), taken back after the call, also if the app was killed meanwhile;
  the speaker on 9 to 11 where there is another place for the sound.
- **"More call buttons": hold, keypad and speaker or Bluetooth on 12 and newer** (`CallControlService.kt`, an `InCallService` without a screen). Android hands
  running calls to such an app only with the app-op `MANAGE_ONGOING_CALLS`, which only adb can set. That also hands over the number; Conduit never reads
  it. So it is no `PhoneSetup.Grant`: only its own click allows it ("More" on the call, which says first what it means, or Settings › Set up your phone), and it goes back the same way
  (`Helpers/CallButtons.swift`, `shell/call_handover.rs`). It works from the next call on (seen on 12 and 16), and the panel says so.
- **Worked from a computer on simulated Android 9 to 17, before and after the click:** mute, hold, keypad, end, 0 crashes; the microphone was read back on 9, 10, 12 and 16
  before, during and after, on 9 and 10 also with the app killed while muted. After the answer the phone still says that the call came in, also when
  it was answered on the phone (9, 10, 12, 16): the panel depends on it.
  **Not tried:** a real phone, moving the sound (simulated phones have one place for it), two calls at once.
- **Linux:** the same buttons on Home. The notice stays on screen and has Mute, Speaker and End call (GNOME shows three buttons).
- **Files, Mac: a click cleared what it had just selected** (since `40089cd`): the page's own tap gesture for "beside the files" also got every click on a file.
  Only the rules had tests, never a click. Now `BesideFiles` (`FileMouse.swift`) lies behind the list. New on both computers: a circle on each file selects with
  no key held, and **Select all**. Tried with real mouse events in a copy of the app, list and tiles.
- **Dragging files out of the Files page ended the Mac app** (2026-12-30, onto a shelf app): macOS asks a file promise for its queue on a thread of its
  own (`com.apple.FileCoordination`), and a method that satisfies a main-actor requirement is main-actor in Swift 6. `Helpers/FilePromise.swift` is
  `nonisolated` throughout; `FilePromiseTests` asks it from another thread, and died on the old code in the same way.
- Recording a call and talking through the computer: 10.7w.

### 10.7w The sound of a call: recording it, talking through the Mac (user decision, 2026-12-30)

- **The user decided:** recording may be built although it also takes the other person; it starts only on a click, says the first time that others may have to be
  told, shows while it runs and ends with the call. The phone's text "Never shared: the sound of a call" became "goes there only while you record it or talk
  through the computer".
- **On the phone:** `linux/crates/conduit-mirror/call-helper` (`conduit-call.jar`, our own; `Shell.java` after scrcpy, Apache 2.0), run as the adb shell like the
  mouse helper, one per call, sound over its standard input and output (`Wire.java`: kind, length, content; 48 kHz, one channel). Recording: `VOICE_CALL`, Android 11
  and newer. Talking: the hidden `AudioManager.getCallUplinkInjectionAudioTrack` and `getCallDownlinkExtractionAudioRecord` (Android 13 and newer, if
  `isPstnCallAudioInterceptable` says yes). `can` asks the phone; where it says no the button is hidden and Settings › Call alerts says why.
- **The phone's own microphone is off only while the computer's sound arrives** (`Leash.java`): on again after 1.5 s without any, when the input ends, when the call
  ends. Killed outright (adbd restarts), the next run turns it on (a note in `/data/local/tmp`). `trap '' HUP` before it: adbd hangs up on its programs when the
  link breaks. If the user muted themselves on the Mac, a pause does not turn it on.
- **What the phone's `VOICE_CALL` and `VOICE_UPLINK` hear is not what is fed in** (measured on the vivo): while the Mac has the call the file is mixed on the Mac.
- **On the Mac:** `CallSoundController` (state), `CallSoundLink` (adb), `CallVoice` (one `AVAudioEngine` with voice processing: without it the other side hears
  itself), `CallRecorder` (`Conduit-Call-….m4a` in the recordings folder), rules in `Helpers/CallSound.swift`. Needs `NSMicrophoneUsageDescription`.
  Measured on the Mac's own speakers: microphone -35 dB without the processing, nothing left with it; all channels it gives are the same.
- **While either runs the call panel can't be closed**, also for an outgoing call; Mute goes to the Mac's microphone; the speaker button is gone; the route is held.
- **Toast panels jump instead of gliding while the displays are off** (`ConduitToastPanel.move`): macOS runs no window animation then, and the card stayed cut off.
- **Tried:** the helper, treated roughly, on simulated Android 11 to 17 (9 and 10 say no); the Mac's own code against simulated 13 and 16. Real vivo call: the other
  phone heard sounds fed in, also with the phone's microphone off, and then the user's voice through the Mac's microphone.
  **Not tried:** any other real phone or brand; whether microphone-off lets fed sound through can't be asked of a phone. Internet calls (WhatsApp and so on) are not
  calls to Android's phone app and don't show here.
- **The recording is written in pieces of 2 s** (`AVAssetWriter.movieFragmentInterval`): `AVAudioFile` leaves a file nothing can open if the app dies before it is
  closed. Killed in the middle, 16 of 17 s were there.
- **One switch for both** (asked for by the user, 2026-12-31, who left the default open): Settings › "Record calls, talk through this Mac" (`conduit.calls.sound`). On by
  default was our choice: neither starts without a click, and a feature that is off is not found. Off: no buttons, the phone is not asked what it allows, and what runs ends at once (the call goes on at the
  phone, muted if it was muted here; the recording is saved). Showing calls at all is "Call alerts"; without it this one does nothing.
- **Microphone and speaker of calls** (`CallDevices`, `Helpers/SoundDevices.swift`, menus in `CallDeviceMenus.swift`; in the call and in Settings): kept by Core
  Audio's UID, default "Same as macOS"; one that is gone leaves the call with macOS's and is used again when it is back. No Developer ID or driver is needed.
  Learned on this Mac:
  - The voice processing takes two unrelated devices (`kAudioOutputUnitProperty_CurrentDevice`, element 1 the microphone, 0 the speakers), but no aggregate:
    those are not listed.
  - Both ends need the same client rate, else -10875. A Bluetooth microphone changes to 16 kHz only after it was opened, so the rate is fixed at 48 kHz.
  - macOS stops the engine once, about a second after it was given a device. Starting the same one again is right; a new one is the next such change, and so on.
  - While it runs every speaker has an input as well (the echo reference), also in `AVCaptureDevice`'s list; `SoundDevice.isMicrophone` tells them apart.
  - It removes everything the Mac plays from the microphone, whichever program plays it: a test sound from the Mac itself says nothing about a voice.
  - A switch takes 1 to 2 s. Silence goes to the phone meanwhile (5 s at most), so that its own microphone stays off.
- **FineTune** (`FineTune.swift`; the user has it): it takes every program's sound at the default speakers and mutes it elsewhere, so a call on another device was
  silent. Conduit tells it the device (`finetune://set-device`), only while it runs and after a speaker was chosen in Conduit once. macOS also turned the call down by
  about 23 dB, because it came out of "another program": `voiceProcessingOtherAudioDuckingConfiguration` (macOS 14).
- **Tried for the devices:** the Mac's code in a simulated call, listened to at BlackHole by a separate program: every switch one start, the phone's microphone off
  throughout, a device "unplugged" and back. Started with a real Bluetooth headset, with its microphone too, which gave only silence (probably in its case).
  The user then switched devices in a real call (2026-12-31): works. **Not tried:** the new recorder in a real call, a voice through a Bluetooth microphone, echo with speakers other than the Mac's own, USB devices, without FineTune
  running.
- **On Linux the same** (2026-12-31): `conduit-mirror/src/call_sound.rs` (the wire, `CallLink`), `conduit-adb/src/call_helper.rs`, and in the app
  `features/calls/sound/`: `rules.rs` (words and states, pure), `flow.rs` (who hears what), `engine.rs` (GStreamer: devices, echo, the file), `devices.rs`, `row.rs`.
  `Conduit-Call-….ogg` (Opus, unbuffered: a crash loses the last second) in Videos › Conduit. The card on Home and the notification have the buttons.
  Learned there:
  - `webrtcdsp` finds the echo by the time each piece was played. With `do-timestamp` it took nothing away (-24 dB at the microphone, -18 dB sent); with times without
    gaps (`Timeline`) -36 to -78 dB. Its `gain-control` makes the rest of an echo loud again, so it is off. A device's `Latency` message has to be answered.
  - Its cost: in the first five seconds or so (also after another device was chosen) words said while the other person talks too can get lost, up to 2 s of them;
    after that nothing. The same with noise suppression off or low, with headphones, and with both talking without a pause, which is the worst case.
  - It is in `gst-plugins-bad`; without it the feature works, and the call says that the other person may hear themselves.
  - Speakers count as open only once something was played: 100 ms of silence at the start, else opening takes 4 s.
  - An echo for a test has to be made inside PipeWire (`filter-chain`): copied by a program it slips by a sample now and then, and nothing could remove it.
- **Tried on Linux:** `linux/scripts/pretend-phone/{calls,callrecord}.py` on Fedora 44 (a pretend helper, a sound server of its own, loudness measured: both ways, mute, other
  devices, unplugged, echo, a broken connection, quitting in the middle); by hand without `webrtcdsp`: the echo is heard (-28 dB) and the hint shows. The whole app
  with the real helper in a call on simulated Android 16, the helper and `CallLink` alone also on 13.
  **Not tried on Linux:** a real call or phone, a real microphone and speakers, Bluetooth, other distributions.
- **Open:** the phone's other sound (Mirror, music) still plays where the computer plays. The Mac-like look on Linux asks for 17 px more than a 1120 px window has on Home
  (also without a call).

### 10.8 Considered and rejected (do not re-propose)

- Both cameras at once (asked 2026-12-29, "only if easy"): a second scrcpy with its own window, encoder and recording, and only some phones
  can open two cameras together.
- Photos, voice messages and documents of a chat inside its alert (user decision, 2026-12-29): only WhatsApp keeps them where Conduit can read
  them, and only once it has downloaded them; the user has automatic download off.
- `panic = "abort"` (UniFFI panic-to-error and tokio `JoinError` need unwinding).
- Longer keepalives (unmeasured battery gain, slower Wi-Fi failure detection).
- Reusing the bridge read buffer on the Mac (minor; the phone already reuses a 64 KiB buffer).
- Moving FFI callbacks to a dedicated thread (Swift listeners only hop to the main actor).
- Flush coalescing (tokio `TcpStream::flush` is a no-op).
- `@Observable` (macOS 13 target).
- Setting `SDL_MAC_BACKGROUND_APP=1`.
- Removing appcompat / Material Components (likely needed by `DesktopActivity`'s XML theme; a refactor, not a perf win).
- Setting `android.enableR8.fullMode` (already the AGP 8.x default).
- A WifiLock on the phone (measure first; power save trades latency for battery).

### 10.9 Post-optimization backlog (user-provided names; no spec exists in the repo yet)

- Hybrid Split-Plane Mode
- Phone Shell
- PC Mode screen recording (the camera and the Mirror can be recorded, see 10.7o)

---

### 10.7x Polish of the whole Mac app, calling a number (2026-12-31)

- **The call panel** (`CallPanelView.swift`): who, the clock, one round red End at a fixed place; four tiles below (Mute, Keypad, Speaker, Hold; Speaker is "Sound"
  while the call is on the Mac); one thing open at a time, always below the tiles. The arrow makes it a small bar with Mute and End, and it stays so
  (`conduit.calls.panelSmall`). It can only be closed while nothing runs. Home's card uses the same `CallControls`. The line says the phone's name only when nothing
  more to the point stands there ("On hold", "Muted", "On this Mac"), or when the call must be ended there.
- **Moved:** Floating alerts and Hide sensitive apps are in Alerts' ⋮ menu; "Find the phone behind a router" and "Use the network cable" are in Settings' Details fold
  under Phones; adb and scrcpy are folded under This Mac and open themselves when one is missing. The settings search opens the right fold.
- **Rules that came out of it:** on a card a button has the role `.surface`, on the page `.tonal` (the colour of cards); a switch that is off has an edge and no ×;
  below `HomeArrangement.isTight` Home's three cards are equally wide and shorten their titles.
- **Call a number:** Home › More, or type a number into the search. Our choice instead of the planned dial pad through the companion: it goes `cmd activity start-activity -a android.intent.action.CALL -d tel:…` as the adb shell,
  which holds CALL_PHONE (seen on simulated 9 to 17). So nothing is asked for and the companion needs no new permission, but it needs the cable or Screen over Wi-Fi.
  `PhoneNumber` lets only digits and one leading plus through; codes with `*` and `#` are refused (they can cost money or change the phone).
  - The search only opens the window with the number filled in, and its line comes last: Return on "1080" or "5555" must not place a call.
  - The number is in memory only. On Linux its `Debug` prints nothing.
  - `OwnCall`: from the click until the phone says the call is over. It makes the panel show for this outgoing call (others made on the phone still don't), under the
    number as typed until the phone's alert has a name; never under Privacy Blur. After 8 s without a call it says what may be in the way (which SIM card, an
    emergency number) and listens for a minute more.
  - **Tried** on simulated phones 9 to 17 with the screen off, and on 9, 12, 14 and 16 locked with a PIN: the call starts within 2 s; an emergency number is never
    called. A number with a plus reaches the modem as typed (seen on 9 and 12); the newer simulated networks hang up on it.
    **Not tried:** a real phone, two SIM cards, a brand that asks before the shell may call.
- **Linux** has "Call a number" too (`conduit-scrcpy/src/dial.rs`, `features/calls/starter.rs`, `ui/call_sheet.rs`), and the Mac's words and button order on the call card.
  All its tests ran on Fedora, and `linux/scripts/pretend-phone/dial.py` clicks through it with a pretend adb. That found one bug: during a call begun on the
  computer the window closed itself without saying "The phone is in a call already". Its call card still has the older rows of buttons.
- **Picture runs** (outside the repo) shared one settings file when run side by side: a click test in one changed the other. Separate bundle identifiers cure that.

### 10.7y A phone whose screen is broken (2026-12-31)

- **"This phone's screen is broken"** in Settings › Set up your phone, kept for each phone (`conduit.phones.brokenScreen`, peer ids; a phone paired
  again keeps it on the Mac). Off by default. `BrokenScreen.swift`, `mirror/broken.rs`. The other Linux look has no such page: there it is with Mirror's switches.
- Mirror opens by itself once each time that phone comes; gone for 20 s counts as gone, so changing from the cable to Wi-Fi opens nothing twice. One that the
  user closes stays closed (scrcpy ends with 0). On the Mac one that the connection ended comes back after 3 s, at most three times in a row; the Linux
  mirror reconnects on its own. Never over PC Mode, the camera, a recording or under Privacy Blur. Not the picture without scrcpy: the phone asks there each time.
- It grants nothing. Its words point to "Keep this Mac allowed" while that is off, and say to do in Mirror what other hints want "on the phone".
  An app that hides its page no longer sends the user to look at that phone.
- `RemotePcAllowed` is `ChosenPhones` now: both switches are lists of phones.
- **Known limit:** over Wi-Fi a dead link can leave scrcpy hanging without an end. Then nothing opens Mirror again until that window is closed.
- **Linux, clicked through** (`dial.py`, both looks, a pretend phone without a picture): Mirror opens when the switch goes on and at the next start, stays closed
  when the user closed it, does not open again after a gap of 5 s, does after 23 s.
- **Mac: built, not tried:** the rules pass their tests and the Settings page was looked at in pictures. No Mirror has opened or come back through this
  switch in the running app yet. No real phone has had it on either computer.

### 10.7z Continue here (2026-12-31)

- **What it does:** the app that is open on the phone moves, still running, into a window on the computer; closing the window sends it back. In the menu bar or
  tray, Home › More and the search; the app's row under Apps then has "Back to phone". `ContinueHere.swift` and `continue_here.rs` hold the same rules, words and
  test cases (`scripts/tests/test_phone_front.py` compares words and phone commands), `ContinueHereController.swift` and `features/app_windows/continued.rs` do the work.
- **How:** one read-only question (what is in front, is the lock closed, `cmd activity stack list`), then scrcpy with `--new-display` without a size (exactly the
  phone's own size and density) and `--no-vd-destroy-content` instead of `--start-app`, then the display goes full screen, then `cmd activity display move-stack ROOT DISPLAY`.
  Android says nothing when it refuses, so the phone is asked 0.2, 0.5 and 1 s later where the app is: here; stayed (the empty window closes); ended (starts again
  in the window). Which app it is, is only read at the click and never logged.
- **It says no, with words,** when the phone is locked, shows its home screen or two apps side by side, when the app hides its page (Android 12+ tells), and for
  Conduit itself. A phone that is only dark, without a PIN, is fine. Android 9 has no second display for it: the phone's whole screen opens instead.
- **Seen on simulated phones 10 to 17** (Contacts with a new entry, the apps' own commands through `continue_here.rs`): right answers when open, asleep, at home, in the overview
  and locked; side by side was only really set on 13, 15, 16 and 17 and refused there. The app arrives within 0.2 s, the phone shows its home screen meanwhile, and the app is
  on the phone again, same process, after the window closed, scrcpy or its server was killed, and the adb link was cut. On 10 scrcpy's picture ends by itself (its encoder fails).
- **Opened on the phone again while its window is here** (simulated 16): Contacts gets a second page there and the first stays here; Settings, which has one page only, goes
  back and leaves the window empty. The next click brings what is in front on the phone into the same window (`fetchAgain`, `fetch_again`). A window from the Apps page is left
  alone, because its app ends with it: there the words are "… is open already".
- **Clicked through on Fedora** (`continue_here.py`, pretend adb and scrcpy, both looks). It found two faults: scrcpy's display line was dropped when it came before the start had returned
  (it now carries the phone's serial; ordinary app windows could miss their full-screen step the same way), and the Mac-like look's own search list had neither this nor "Call a number".
- **Seen on the vivo (Android 16, OriginOS 6),** with Settings: the question takes 0.25 s; over in 0.2 s and back, same process, also when scrcpy is killed.
- **An app goes on where it was only when both screens offer the same.** The user's first try (vivo, 2026-12-31): the file app lost a typed search and YouTube its video, at each move. The event log named the change
  as 8, `CONFIG_TOUCHSCREEN`, same process: the phone's screen has `finger`, scrcpy's display `-touch`. Without a running Mirror the mask is 0x38, because scrcpy's made-up keyboard counts too.
  So the window uses `--keyboard=sdk`, and a helper on the phone makes its screen a twin of the phone's: `Twin.java` in `conduit-mouse.jar` compares both in `dumpsys window displays`, makes a
  touch panel (UHID, it never sends anything) and, while the phone's screen has a keyboard, a keyboard too, and ties them to that display (`addUniqueIdAssociation`, `…ByPort` from 15 on). It says `ready` only when Android counts
  them; Android 15 often counted too early, so a device that comes and goes makes it count again. It holds until its input ends *and* the display is gone, so the way back is the same, also
  with the window's own close button; `nohup`, because adbd ends it with a pulled cable otherwise. `ScreenTwin.swift`, `conduit_mirror::twin`.
- **Android 10, 12 and 13 can't do that:** adb's shell may tie a device to a display only from 14 on. There, on Android 9, and wherever the helper says `refused`, nothing moves and the phone's whole screen (the Mirror)
  opens instead, with words why; the app stays where it is. After `unsure` or a failed start it does so for that click only. Android 11 builds no page anew for a touch panel (`canMoveRunningApps`, `can_move_running_apps`).
- **Simulated phones hid the fault,** because their eleven touch panels and their keyboard count for every display. With all but one panel and the keyboards unplugged (`/sys/bus/virtio/drivers/virtio_input/unbind`, root) they act
  like a real phone. Counted there with a page of my own that handles no change itself and holds a half-typed text. Without the helper: built twice more and empty on 10, 12 and 13 (10 on an overlay display, because scrcpy's picture ends there), 0 on 11.
  With it: **0 on 14, 15, 16 and 17**, there and back; the text was looked at afterwards on 14, 15 and 16. On 14 and 16 also 0 when scrcpy and the helper's adb were killed at once. The helper takes 0.5 to 2.8 s.
  With a Mirror open: 0 on 15, 16 and 17. Only when the Mirror was opened a moment ago on 15 it is one, before the move: Android notices the Mirror's own keyboard late, at the next device that comes.
- **On the vivo (Android 16, OriginOS 6, a Mirror open):** the finished helper with the Settings app, started from a script: `ready`, 0 rebuilds there and back by the event log, nothing left behind.
- **The user's try with the finished Mac app and the vivo (2026-12-31):** a half-typed search in the file app and a playing YouTube video both went on where they were. That phones with Android 9, 10, 12 and 13 show the whole
  screen instead is fine with the user (decision, same day).
- **Not tried:** the finished Linux app with a real phone, games, an app that refuses other displays, any other brand, a Mirror that is opened or closed while the window is there (its keyboard then makes the two screens differ).

### 10.7za Calling somebody by name (2026-12-31)

The user's wish: "no one remembers the whole number". "Call a number" on the Mac and on Linux now takes a name too.

- **The phone looks, the address book never leaves it.** `contacts.find` (text, limit) → allowed or not, and at most 50 people with name, number, kind and star; without
  text the starred ones. `conduit-protocol/src/contacts.rs` and `Contacts.kt` read the same golden bytes (`testdata/contacts.hex`). Asked 0.25 s after the last key,
  only the newest answer counts, nothing is kept once the window is closed, and `Debug`/`toString` print no content.
- **Its own switch on the phone,** Settings › Calls › "Contacts for calls", off at first. Contacts may already be allowed for the name of who is calling; that does not cover
  the search (the reply is "not allowed" then). From the computer "Allow on the phone" starts `.AskForContacts` over adb, a second name of `MainActivity` guarded by
  DUMP: it shows Conduit's own question, then Android's. Never `pm grant`. The open window looks again every 1.5 s, so it also notices a switch turned on by hand.
- **Return picks, a second Return calls.** Picking only fills the number in; a number typed in full is called by one Return as before. Rules, words and test cases are the same in
  `ContactSearch.swift` and `contact_search.rs` (`scripts/tests/test_phone_front.py` compares the words). The search of the app (⌘K, Ctrl+K) does not look for people: it would send every key to the phone.
- **What is left out:** numbers with `*` or `#`, with a pause or an extension, and with letters; `PhoneNumber` checks each again on the computer. The same number of the same person
  in several accounts is there once. A number that looks like a date in its country's spelling (12-34-5678) is shown bare.
- **Three seconds at most** on the phone (`CancellationSignal`): all its answers go through one line. An older companion answers 404, and the window says to update it.
- **Privacy Blur** keeps the favourites out of the window; a typed name still works.
- **Found on the way:** GTK's `is_visible()` is false while a parent is hidden, so the "Allow on the phone" part never showed; `set_text` tells of two changes, the first to nothing, which
  made the window forget who was picked. Android's own question ignores a tap while something lies over it (here a simulated second display left over from another test).
- **The question is started the way the home screen starts an app** (MAIN, LAUNCHER). Without that a later tap on Conduit's icon put a second page on top of the first one (simulated 9).
- **Seen:** simulated 9, 10, 11, 12, 13, 14, 15, 16 and 17 with made-up people: refused, asked, "Cancel", allowed, found by name, by number and in Devanagari, favourites, a limit of one,
  taken back; 2 to 21 ms for each search, no name in the phone's log from Conduit. On 9 and 16 also: Conduit closed before the question, over another app, Android's "Don't allow", then from the launcher and
  from Recents, where the question does not come back. The Linux window clicked through on Fedora with a pretend phone (`dial.py`, both looks, real key presses); the Mac's only as pictures and by its unit tests.
  **Not tried:** any real phone, thousands of contacts, the contacts apps of Samsung, Xiaomi, vivo and other brands, the arrow keys and Return in the Mac's window.
- **adbd on Android 17 writes every shell command into the phone's own log,** so also the number of a call that is started from the computer. Other apps can't read that log. Names never go over adb.

### 10.7zb The Mac app used half a core while music played (2026-12-31)

- **Seen by the user as heat.** The running app (Release, Home open): 40 to 50 % of a core while the phone played something, 2 % when paused, same window. The wavy player line was a
  `TimelineView(.animation)` at 30 steps a second, and on macOS each step made SwiftUI lay out the whole window (`sample`: `NSHostingView.layout` in every frame).
- **Now** `PixelLayerMotion.swift` draws the line once and Core Animation moves it (as `AmbientBackground` did already); SwiftUI only writes the time beside it. The pulsing dot of "Connecting…" had the same fault and
  is done the same way. Real Home page with made-up music in a debug build, 5 s each: old line 101 % of a core, new line 5 %. Small differences: the wave's left end is cut straight, and the knob rests on the middle line.
- **A fault of the first version, found by the user:** the bar stood still until the pointer came near. It got its position as a closure, which looks unchanged to SwiftUI while time goes by, so nothing was updated after the first second.
  Now `ProgressRun` (a value: where, how fast, since when) is handed over once and the layer glides to the end of the track by itself. Watched second by second in the real `PlayerTimeline`, in an invisible window without a
  pointer: playing, paused, sought, double speed, hidden and back, end of the track, next track, Reduce Motion.
- **Guard:** `scripts/tests/test_mac_motion.py` refuses `TimelineView(.animation`, `repeatForever` and the like in the Mac app. Slow timelines (a clock) are fine.
- **Less heat while building:** `build-rust-ffi.sh` leaves the library alone while the code, the tools and the results are the same (`macos/Libs/.built-from`): 0.8 s instead of a whole release build at every install.
- **The finished app** (Release, the user's own music, Home open, Mirror running): 3.6 to 4.2 % of a core, against 40 to 50 % before (the first version: 5.0 to 5.6 %). 2 to 3 % without music. The user finds the line good.
- **Not looked into:** the window server stayed at about 50 % of a core with and without music (Mirror open, two screens), and the same line on Linux and in the phone app.

### 10.7zc Phone apps in the Dock and the app menu (2026-12-31, first of the approved features; not tried by the user yet)

- **Mac:** Apps page, an app's menu, "Add to this Mac's apps" makes a small app in `~/Applications/Phone Apps` (`PhoneAppBundle`, `PhoneAppIconTile`, `PhoneAppLaunchers`). Spotlight finds it; the user drags it to the Dock.
  Conduit never changes the Dock's settings. The app is a shell script that hands Conduit a file of its own bundle with `open -g`. **No address (URL scheme) on purpose:** any web page could call one. Conduit opens only what a bundle it made asks for.
- **Linux:** the same menu entry makes `~/.local/share/applications/io.conduit.Conduit.phone.<package>.desktop` (`conduit_platform::phone_apps`, `features/phone_apps.rs`), which runs `conduit --open-app=<package>`; Conduit's own window stays closed.
  Without a tray (GNOME) Conduit started that way ends with the app's window, and shows its own only when the app did not open.
- **A click** brings an open window to the front, else opens the app; it starts Conduit when needed and waits up to 25 s for the phone, with a message. Not paired, no way to the screen, app gone from the phone: said in words.
- **The name comes from the phone:** no line break, path or hidden character gets into a file name, the plist or the desktop entry (tests). Only what carries Conduit's mark is ever removed; it goes with uninstalling the app through Conduit
  and with unpairing the last phone that has it.
- **Android 9** has no own displays: the entry is greyed out and says so.
- **Found by trying:** macOS starts a bundle made on the Mac itself without a warning (`spctl` still calls it "rejected": it must be made anew, never copied); a window opened from the background does come to the front; icons in Apple's
  shape are not put on a grey plate, also with the "Clear Dark" icon style (then every icon is grey, Apple's own too).
- **The app's window has the app's icon** in the Mac's Dock instead of scrcpy's (`SCRCPY_ICON_DIR` per app, `AppIconCache.windowIcon`); beside the pinned icon there is still a second one, as the window belongs to another program.
- **Right after a start the pairing is not known yet** (Keychain): a click waits then, and does not say "pair your phone".
- **A click with Conduit closed gave up too early** (found by the Debian run, both apps): "no way to the screen" counted its two seconds from the click, which a slow start had used up. It counts four from the moment the phone is there.
- **Checked:** Swift tests; the real waiting code against a pretend phone (23 checks, `flow` in the scratch folder, not in the repo); all Linux tests in Debian 13; `linux/scripts/pretend-phone/menu_apps.py` (24 steps: added, `desktop-file-validate`,
  clicked with Conduit running, closed and without the cable, removed); on Debian's GNOME the entry is listed, found by the search, and a click without a paired phone says so. **Not yet:** the click in the installed Mac app, the Dock's
  own behaviour, a real phone on Linux, other Android versions through this way. On Linux the window still counts as "scrcpy" for the dock, not as the app's own icon.
  The phone sends icons of 96 px: a little soft in a large Dock; sharper ones need a change in the phone app. Linux tests run on the Debian VM from now on, not on Fedora (user, 2026-12-31).

### 10.7zd What's running on the phone (2027-01-01, second of the approved features; not tried by the user yet)

- **What it is:** downloads, timers, stopwatches, directions, workouts and the like stand as one line each on Home ("Running on your phone", three and "2 more") and in the menu bar's or tray's menu, with a bar or a clock, up to two of the
  app's own buttons and "Open on the phone". Nothing is configured, and nothing shows while nothing runs.
- **The phone decides** (`LiveRow.of`, pure, no app or brand names): a bar, a running clock, one of Android's categories for it, or a "promoted" alert. Music and calls have their own cards. A full bar on an alert that can be swiped away is done.
- **On the wire** it is a tail behind the alert's record and behind the list (`notif/live.rs`, `testdata/notification_live.hex`): an older app on either side reads the rest as before. Clocks are sent as an offset, so the computer counts by itself and a timer sends nothing.
- **Clocks that the alert's fields don't tell** (`DrawnClock.kt`): Android's own clock app draws its timer in a layout of its own, with empty fields. The phone app builds that layout without showing it and asks its `Chronometer`, with public functions only.
  A layout without a clock is looked at once. Android 17's alerts with numbers (`MetricStyle`) keep theirs under undocumented keys, read off a simulated phone; if they change, the line has no clock.
- **A running alert never pops up**, and does once it is done. It is not kept under "Earlier".
- **Less drawing:** a download changes four times a second and used to draw the whole Mac window each time. Now its own line follows at once and everything else once a second (`Pace`; `STEPS` on Linux).
- **The tray can't tell that its menu is open**, so it names the time ("Tea · until 14:32") where the Mac's menu counts.
- **Hidden apps** show their name, bar and clock, no words and no buttons. Apps silenced on the computer are left out of the menus; on Linux Privacy Blur empties the tray's lines.
- **Checked:** all gates; `linux/scripts/pretend-phone/running.py` (19 steps, among them: the button in use keeps the keyboard's focus while the line follows and others join); simulated phones, see `docs/design/2026-12-31-what-comes-next-plan.md` row 2.
  **Not yet:** the installed Mac app, a real phone, and which apps OriginOS keeps for its island.

### 10.7ze One Conduit at a time on the Mac (2027-01-02)

- **The bug:** "connection closed by peer" every 3 s on the cable. Two copies ran: the one in `/Applications` (opened from Spotlight, which doesn't search the hidden `macos/.build`) and the build from this checkout. Both have the pairing, and the phone
  keeps one Control session, the newest (`swapSession`), so each copy ended the other's. Quitting one stopped it at once.
- **The fix:** `SecondCopy` (started from `main.swift`, before `AppDelegate` exists) lets the copy that runs longest stay (`Helpers/OneCopy.swift`, by the system's start times). The later one shows it, or passes on the phone app that was clicked in the Dock,
  and quits. `run-macos.sh` stops when a copy from another folder is still open. Builds older than this don't know the rule: replace them. Linux had it already (`app.rs`: GTK's application id, without `NON_UNIQUE`).
- **Checked** with two small apps around the same code (open, a file, a file alone, both at once five times); not with two full Conduits.
- **Seen on the same day, not changed:** with the Mac on the phone's USB tethering and USB debugging missing, there is no way in: the phone closes connections from its tethering interface within 5 ms, before the handshake (F-08, `USB_TETHER_PREFIXES`);
  the Mac's log says "ConnectionReset" or "closed by peer". That was the outage from 12:07 to 12:34. No `tcpip` request of Conduit's came before the USB resets at 12:33 and 12:35: the phone did them. Whether a paired computer may connect that way is the user's decision.

### 10.7zf Updating the phone app from the computer (2027-01-02)

- **Why:** both apps bring the phone app of their own release, but only the guide for a new phone ever installed it. Whoever updated the computer kept the old phone app, and nothing said so.
- **What:** Home says that the phone's Conduit is older and offers **Update** (cable, or Screen over Wi-Fi). Only between releases (`yyyy.mm.dd[.N]`): a build made at home (`0.1.0`) gets no offer. Rules and words: Mac `Helpers/PhoneAppUpdate.swift`,
  Linux `conduit-scrcpy/src/phone_app_update.rs`; the work: `PhoneAppUpdateController.swift`, `conduit-gtk/src/phone_app_update.rs`.
- **Once, from 2026.12.27 or older:** that app has another signing key, so Android refuses the update. Home then says what is lost and offers **Replace** (cable only): uninstall, install, pair again over the same cable as the same phone, with no
  question whether it is the same. After a failed try "Try again" goes on with the serial it remembered, because without the app the phone doesn't count as plugged in.
- **Checked** with Android 16 simulated and the real release files (v2026.12.27, and the trial build with the permanent key): Mac 9 s, Linux 5 s, Linux in both looks; an update with the same key 3 to 4 s; an install the phone refuses, then again.
  Not tried: over Wi-Fi, and on a real phone. Not covered: Conduit quits between the two steps; then unpair the phone, and the guide installs it.

### 10.7zg Trackpad scrolling in the Mirror, and "Wi-Fi" on a network cable (2027-01-02)

- **The bug:** scrolling in the Mirror was jerky on the Mac. SDL makes 0.1 notch of every point on a trackpad, and Android scrolls 64 dp per notch: a page went 5 to 6 times as far as the fingers, in steps of 16 px. The line was fine (3 ms, no loss).
- **The fix:** `scripts/scrcpy-trackpad.patch`. The client asks macOS whether a scroll is a trackpad's, turns points into the phone's pixels for this window, sends whole pixels and keeps the rest (apps drop fractions). A wheel is as before. The app
  tells it the page's size (`Helpers/TrackpadPage.swift`, file in `CONDUIT_PAGE_DP`): `wm size` and `wm density` for the phone's own screen, scrcpy's display report for PC Mode and app windows.
- **Measured** on a plain page (simulated phone, window 369 points wide): 20 points moved it 340 px before, 58 px now; 100 points 292 px, 200 points 585 px. That is 1:1. Linux had its own scale already (40 points per notch).
- **The name:** the Mirror's numbers and PC Mode's Quick Settings said "Wi-Fi" although the Mac used its Ethernet adapter: "Ethernet" was kept for a phone that feeds the router by cable itself. They now name what this Mac uses, as Home does
  (`bridgeLeavesByCable`). The picture's settings still follow `bridgeIsWired`, because a phone on Wi-Fi is the slower half.

## 11. Probes and tooling reference

**`scripts/probes/perf-baseline.sh`** (not read-only: it sends key events, launches the app and resets `gfxinfo`; results in `scripts/probes/results/perf-<timestamp>/`)

| Subcommand | Does |
|---|---|
| `phone` | prints the resolved phone serial (`CONDUIT_PHONE_SERIAL`/`ANDROID_SERIAL`, else the single `model:` USB device with the companion) |
| `route` | shell, Conduit.app pid and route (`usb` / `wifi:<ip>` / `none`, from `lsof`) |
| `sizes` | bundle, binary, FFI, APK sizes, release profile, Android shrink flags |
| `android` | companion idle metrics (meminfo App Summary only, `/proc` CPU, threads, wake locks, alarms, jobs, gfxinfo) |
| `android-service` | same with `MainActivity` finished via Back and the screen off |
| `mac <label>` | 60 s settle, then footprint / vmmap / ps / `top -c d` (CPU, idle wakeups) |
| `transport [args]` | builds `rtt_probe`, quits Conduit.app, runs the probe, relaunches the app |
| `guided` | sizes + android + scenarios A-G + transport (1 GiB, 5 failovers) |
| `mini` | resolves the phone; if the app is not steadily on USB runs `--pairing-check` + `--auth-check` and stops on BadProof; then `android-service` and `transport --bench wifi --idle-secs 20 --size-mib 256 --screen-plan on,on,on,off,off --failover-wait-secs 30 --replug-cycles 1 --replug-observe-secs 20` (~7 min) |

Environment: `SETTLE_SECS` 60, `TOP_SAMPLES` 7, `TOP_INTERVAL` 5, `ANDROID_CPU_SECS` 60 (`mini`: 30), `OUT`,
`CONDUIT_ADB` (argv-logging wrapper for audits), `CONDUIT_PHONE_SERIAL`, `MINI_SIZE_MIB`, `MINI_SCREEN_PLAN`.
Prompts use Terminal when interactive, otherwise local `osascript` dialogs. `wait_route` needs 3 consecutive
matching samples 1 s apart (a failed handshake shows an ESTABLISHED socket for ~50 ms).

**`crates/conduit-ffi/examples/rtt_probe.rs`**: reads the Keychain item through `/usr/bin/security` (in memory,
wiped, never printed), resolves the phone like the script, and creates `ConduitClient` with that serial.
Standalone modes: `--selftest`, `--pairing-check` (Mac peer-id prefix vs Bonjour adverts; never connects),
`--auth-check` (one raw v3 handshake over the phone's own `adb forward`; reports BadProof/Paused/closed). Bench
flags: `--bench usb,wifi|none`, `--idle-secs`, `--size-mib`, `--failover-cycles`, `--screen-plan`,
`--failover-wait-secs`, `--replug-cycles`, `--replug-observe-secs`. Output prefixes `RESULT`, `ERROR`
(connection problem on every Reconnecting), `TCPPROBE` (errno-level connect to each endpoint, ≤3 accepted between
Wi-Fi logins), `PHONE` (pid, wakefulness, Doze, `ss -ltn` listener, freezer, recent `am_*` events), `ENDPOINTS`,
`EVENT`, `INFO`. Writes/deletes only `/sdcard/Download/conduit-perf/probe.bin`. Conduit.app must be quit (the
phone keeps one control session).

**`scripts/probes/pc-mode-probe.sh`**: `SERIAL=<phone or 127.0.0.1:<port>> MODE=<mode> bash ...`; restores
`enable_freeform_support`, `force_desktop_mode_on_external_displays`, `force_resizable_activities`,
`enable_non_resizable_multi_window`, media volume and display power on exit.

---

## 12. Exact next steps, in order

**Current track (2026-12-31):** `docs/design/2026-12-31-what-comes-next-plan.md`: every Apple Continuity feature against Conduit, what only
Android makes possible, the order to build in, what adb may do on Android 9 to 17, and since the evening also speed, polish, testing and the way to a release.
"Continue here" is done. Its features (tables B and C) are approved; everything marked *new* is not. Building is paused on the user's word (their Mac ran hot).
Proposed first: the wavy music line on the Mac's Home (section 10 there: 25 to 45 % of a core, 0.75 % on 2026-12-05).

Before that (2026-12-24): `docs/design/2026-12-23-screen-power-and-hardening-plan.md`. Phases 0-2 are done (10.7j, 10.7k);
then came Phase 3, link drops and Mirror recovery, which the user put before the notification bugs of step 1.

0a. **Zero-touch connection (10.7b):** verified live (commit `5745afe`). What stays manual is OS consent only:
   "Allow USB debugging" on the phone and macOS Local Network approval (once per signing identity).

0. **After the audit sweep (10.7a):** install the new optimized APK on the V2437, run the Release probes
   (`perf-baseline.sh mini`, `rtt_probe` replug/failover) and the on-device checks listed in
   `docs/audit/IMPLEMENTATION_LOG.md`, and record the numbers in `docs/perf/`.
1. **Fix the notification bugs (7.1) first**: stale/out-of-sync rows and missing WhatsApp/Telegram/Instagram
   messages. Start with the read-only diagnostics on the V2437 to confirm which causes apply, then fix phone
   extraction/sensitivity/rebind, Rust resync retry and fingerprint, and Mac stale-state handling, with content-free
   tests on all three layers. Requires a working pairing to test end to end, so do step 2's re-pair early.
2. **Re-pair the V2437 via QR** (8.3), confirm with `rtt_probe --pairing-check` and `--auth-check`, then
   optionally run `CONDUIT_PHONE_SERIAL=<phone> ./scripts/probes/perf-baseline.sh mini` to close the Wi-Fi
   transfer and failover baselines (7.3) and record the results in `docs/perf/baseline-2026-12-05.md`.
3. **Execute optimization Phases 1 -> 4** (section 10), one clean verified commit per phase, each with the four
   gates and a Release re-measurement. Ask before every commit.
4. Then the backlog (10.9).

Housekeeping to raise with the user (not approved): commit or discard the Phase 0 probe files and the empty
result folders; decide whether `scripts/probes/results/perf-*` should be git-ignored; refresh `README.md`;
update or retire `.kiro/steering`.

---

## 13. `.kiro` rule reconciliation

`.kiro/steering/*.md` was left unchanged in this audit. `CLAUDE.md` / `AGENTS.md` supersede it:

| `.kiro` rule | Reality in the code | Resolution |
|---|---|---|
| swift.md: `SDL_MAC_BACKGROUND_APP=1` for scrcpy | `ScrcpySessionManager.environment()` removes it (`=1` hides windows, blocks focus) | Keep the code (decision 1); rule updated in CLAUDE/AGENTS; edit swift.md in Task 13 or retire `.kiro` |
| core.md: bind sockets strictly to `127.0.0.1` | Phone binds `*:27777` with Wireless Mode + pairing (Slice 7.5); Mac QR pairing listener binds one LAN interface for ≤120 s; Mac dials LAN peers | Loopback by default; LAN only behind pairing, `LanAccessGuard` and v3 auth (CLAUDE rule list) |
| core.md: zero outbound network calls | Runtime: none besides the paired phone. Build time: `build-scrcpy.sh` clones from GitHub; cargo/gradle fetch deps | Runtime rule kept; build-time fetch documented |
| kotlin.md: CompanionService binds `127.0.0.1:27777` | Same as above (wildcard in Wireless Mode) | Documented |
| kotlin.md: AndroidX core/lifecycle/Material3 only | Uses appcompat 1.7.0, Material Components 1.12.0, zxing core 3.5.3, Compose (no `material3` artifact; custom Pixel design system) | Existing deps accepted; no new heavy deps |
| core.md: run `xcodebuild ... CODE_SIGNING_ALLOWED=NO` as the macOS test | Xcode has no test targets; tests run with `swift test --package-path macos` | Both are gates |
| swift.md: unsigned local builds | Unsigned `xcodebuild`, then `run-macos.sh` signs the bundle (Local Network privacy needs a bound Info.plist) | Documented |
| rust.md, core.md (path jail, no shell interpolation, no logging of content, the ban on the legacy product name) | Hold in the code | Carried over unchanged |

---

## 14. Appendix

**Test-count history** (from commit messages and this audit): Slice 8.1 cargo 25 suites / gradle 221; Slice 8.2
cargo 295 / gradle 265 per variant; Slice 8.3 cargo 307 / gradle 265; Slice 8.4 cargo 316 / gradle 270; Checkpoint
3 swift 143 / gradle 299; Checkpoint 4 (`a226d77`, verified 2026-12-05) cargo 325 / swift 268 / gradle 306 per
variant; `rtt_probe` example 4.

**Result folders** (`scripts/probes/results/`, git-ignored and local only): `V2437-OriginOS6.md` + `V2437-OriginOS6/` (probe logs);
`perf-20261205-052258` (guided Phase 0 run: sizes, Android UI-inflated, scenarios A-G, USB transfers, aborted Wi-Fi
and failover); `perf-20261205-123906` (mini pass 1: service-only Android, AuthRejected); `042108`, `042502`
(aborted by the old route detector); `065628`, `123751`, `123842`, `131432`, `152658` (empty: created by probe
subcommands or aborted pre-checks).

---

## 15. Linux port

Added 2026-12-19, in one project with the Mac app since 2026-12-25. Sections 1-14 describe the macOS app; this
section summarises the Linux host. Details live in `docs/linux/`:
[`PLAN.md`](linux/PLAN.md) (architecture, phases, dependencies), [`DESIGN.md`](linux/DESIGN.md) (design system),
[`TESTING.md`](linux/TESTING.md) (gates, live checks `L-1`..`L-12`, VM steps, perf probe notes) and
[`STATUS.md`](linux/STATUS.md) (feature parity matrix: implemented / live-verified / gap). User-facing install and
desktop setup: `linux/README.md`.

### 15.1 Architecture

`linux/` is a **separate Cargo workspace** (`linux/Cargo.toml`, target dir `linux/target`) so GTK never enters
the root `cargo test --workspace`. It path-depends on the shared core in `crates/` and uses `conduit-ffi` as a
plain Rust library (no UniFFI codegen). The only core change is additive: `ConduitClient::vfs_backend()` in a
plain, non-exported `impl` block (`crates/conduit-ffi/src/{lib,files}.rs`), so the FUSE mount reads through the
same 2 s cache as WebDAV and the Swift bindings do not change.

| Crate / path | Role (macOS counterpart) |
|---|---|
| `linux/crates/conduit-adb` | adb discovery (`$CONDUIT_ADB`, PATH, SDK dirs), safe serial selection, argv runner with timeouts and guards (no serial-less device command, `tcpip` only for the shared port 5555, nothing else names that port) (`AdbTarget`, `AdbRunner`, `AdbDeviceList`) |
| `linux/crates/conduit-scrcpy` | scrcpy presets and argv, session manager (SIGINT -> TERM -> KILL), vetted `PhoneShellCommand` builders, PC Mode (guard journal, planner, task parser, tile engine), quick actions, Wireless scrcpy helpers, camera / v4l2loopback (`Scrcpy/*`, `ScrcpySessionManager`, `FreeformSettingsGuard`, ...) |
| `linux/crates/conduit-platform` | XDG paths, JSON settings (0600), secrets (Secret Service over D-Bus or a 0600 file; same `CNDT` payload), freedesktop notifications, clipboard (wl-clipboard / xclip), mDNS discovery (`mdns-sd`), capability probe |
| `linux/crates/conduit-fuse` | phone storage as a FUSE mount (`fuser`, `fusermount3`) at `$XDG_RUNTIME_DIR/conduit/<device>`; writes staged and uploaded on close (`MountManager` + WebDAV) |
| `linux/crates/conduit-e2e` | phone-free end-to-end tests: an in-process mock companion speaking the real v3 protocol |
| `linux/conduit-gtk` | the `conduit` binary, GTK4 + libadwaita (feature level `v1_5`, Ubuntu 24.04): `app`, `client` (tokio runtime hub, listener events into the GLib loop), `session`, `state`, `toasts`, `tray` (`ksni` StatusNotifierItem), `features/` (notifications, clipboard, handoff, mount, app windows), `scrcpy_ui/` (Mirror, Camera, Wireless scrcpy, PC Mode + taskbar), `wireless_video/` (H.264 fallback, cargo feature `wireless-video`, GStreamer), `shortcuts/` (GlobalShortcuts portal), `theme/`, `design/`, `ui/` |
| `linux/packaging` | `io.conduit.Conduit.desktop`, autostart entry, AppStream metadata, hicolor icons (`icons/generate-icons.sh`), `arch/PKGBUILD` (`conduit-git`), `fedora/conduit.spec`, `debian/` |
| `linux/scripts` | `run-linux.sh`, `test-linux.sh`, `design-shots.sh`, `probes/phone-serial.sh`, `probes/perf-linux.sh` |

Linux-specific decisions: live alerts use the notification server (Wayland gives clients no free positioning)
with an in-app toast fallback; background mode (`--hidden`) exists only when a tray host is running, otherwise the
window quits on close; the phone camera can feed v4l2loopback (`--v4l2-sink`); the app shows the phone itself (`conduit-mirror`, `embed/`),
and the windows it leaves to scrcpy use the distribution's, without Conduit's patches. The safe phone selector returns `None` rather than an empty argument list, so the macOS
`AdbTarget.selector == []` gap (rule 2) cannot occur on Linux.

### 15.2 Commands (each verified to exist on 2026-12-19)

```sh
bash linux/scripts/test-linux.sh [--clippy] [--locked] [--linux-only|--core-only|--lint-only] [--no-lint]
cargo test --manifest-path linux/Cargo.toml --workspace
cargo test --manifest-path linux/Cargo.toml -p conduit-adb      # one crate at a time
bash linux/scripts/run-linux.sh [--release] [-- --hidden]
cargo run --manifest-path linux/Cargo.toml -p conduit-gtk --bin conduit -- --design-gallery   # design QA window
bash linux/scripts/design-shots.sh [--out DIR] [--gallery-only|--app-only] [--release] [--scale 1|2] [--schemes light,dark]
bash linux/scripts/probes/phone-serial.sh [--self-test]         # exit 0 one phone, 1 none, 2 several, 3 adb missing
bash linux/scripts/probes/perf-linux.sh [--build] [--runs N] [--idle-secs N] [--real-profile] [--record [LABEL]] [sizes|startup|idle|all]
bash linux/packaging/icons/generate-icons.sh [--check]
(cd linux/packaging/arch && makepkg -si)
```

CI: `.github/workflows/linux.yml` (Ubuntu 24.04 and an Arch container; `test-linux.sh --locked`, plus
`makepkg --printsrcinfo` on Arch), tests only. `release.yml` builds and tries the packages.

### 15.3 Status and known gaps

Everything the Mac app has is built on Linux too, except what `docs/linux/STATUS.md` lists as a gap; that file has
one row per feature and is the one to keep current. What matters most (2026-12-26):

- **One real phone so far on Linux** (Galaxy J6, Android 11, with Fedora 44 and KDE in a virtual machine, 2026-12-26).
  Works: pairing, Wi-Fi and USB with the change between them, the files folder both ways, the clipboard, alerts with
  Dismiss, a link to the phone, Screenshot Handoff, the phone's sound alone, app details and Force Stop, a phone app
  update over Wi-Fi that reconnects by itself, the mirror with its buttons, screenshot, recording, rotation and the dark phone screen,
  PC Mode with windows and tiling. Not tried with a phone: App Windows (Fedora has no scrcpy), the camera of a phone
  where it works, the webcam, calls, Bluetooth, GNOME, real graphics hardware. Checks to run: TESTING.md section 3.
- **Without FUSE there is no phone in the file manager:** the app says how to install `fuse3`. A WebDAV fallback was
  planned and never built.
- **Packages:** Arch, Fedora, Debian/Ubuntu and an AppImage are built by `release.yml`, installed and started there
  (x86-64). They are not signed and in no repository. Flatpak is likely unsuitable (adb needs `--device=all`).
- **A window of the distribution's scrcpy** lacks what Conduit's own full view and the Mac's client can do
  (double-tap, rotation of the camera, Game Mode).

### 15.4 Measurements

`docs/perf/linux-2026-12-26.md`: starts in about 0.1 s and idles below 1 % of a core, in a virtual machine.
`docs/perf/linux-baseline-2026-12-19.md` has a real graphics chip, but is from before the pages were rewritten.

### 15.5 Android companion with a Linux desktop (2026-12-20)

- **Computer-neutral UI.** No user-facing string says "Mac": the companion shows the paired computer's own name
  (`CompanionStatus.computerName`, the name it sent while pairing) or "your computer". Protocol identifiers
  (`MacTheme`, `ThemeSource.MatchMac`, `resumeMac`) are unchanged; `MatchMac` is persisted by name.
- **Home redesign.** Hero card ("Connected to <name>", link ring), live banner (Find My Phone ringing, camera or
  mirror live, with Stop), quick-action grid (Send files, Send clipboard, Control PC, Screen mirror, PC Mode,
  Phone camera). Every tile does something; the last three start and stop on the computer (`surfaces.state` RPC and
  `surfaces.request` and `surfaces.lens` pushes, `crates/conduit-protocol/src/surfaces.rs`, 2026-12-27). The computer tells what runs and
  what could start; scrcpy's mirror and PC Mode are invisible to the phone app otherwise. "Control PC" opens the route `remote_pc`
  (`CompanionRoutes.REMOTE_PC`) as a full-screen sheet that calls `com.conduit.companion.remotepc.RemotePcScreen()`.
- **Setup tab** (was "Access"): live permission checks with OriginOS 6 steps, Restricted settings walkthrough
  (App info › ⋮ › Allow restricted settings), install source (`InstallSourceInfo`) and the
  `android:access_restricted_settings` app-op as Android reports them, and a copyable adb grant list.
- **USB route.** Installs made with `adb -s <serial> install -r` are not marked as restricted, and keep pairing
  (`optimized` is debug-signed). The grants Android allows over adb are the single list in
  `android/app/src/main/java/com/conduit/companion/PhoneSetup.kt` (`PhoneSetup.ADB_GRANTS`, argv after
  `adb -s <serial> shell`, each with a read-only verify command). Opt-in grants (Conduit Input accessibility,
  phone state, answer calls) must only run when the user enabled that feature. Never report a grant as done
  from the command's exit status; the companion's Setup tab is the source of truth.
- **Linux toolchain.** `scripts/android-env.sh` also finds `~/.local/jdk17/*` (Temurin tarball), `/usr/lib/jvm/*`
  and `~/Android/Sdk`, and works when sourced from zsh. The SDK licence must be accepted by the user
  (`~/Android/Sdk/cmdline-tools/latest/bin/sdkmanager --licenses`) before Gradle can fetch
  `platforms;android-35` and build-tools.
