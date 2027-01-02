# Windows security rules for Conduit

macOS and Linux give Conduit protections that Windows does not: per-app Keychain access, quarantine flags
on downloads, a file system that keeps names exactly as written, per-user loopback in practice, and no
persistent notification history. On Windows each of these has to be built in. These rules add to the
invariants in `WINDOWS-PORT-PLAN.md` §4.4 and the root `CLAUDE.md`. Where they are stricter, they win.

Source: a review of the imported `windows/` code and the Windows paths of `crates/` on 2026-12-31
(19 findings). **A** = Manoj (platform/Rust), **B** = Yashas (Flutter UI). Status: ✅ done, ⬜ to do.

## 1. Files and names that come from the phone

The phone chooses file names. Windows silently drops trailing dots and spaces (`x.exe.` becomes `x.exe`),
treats `name:stream` as an alternate data stream, and reserves `CON`, `NUL`, `COM1`… in every folder.

| # | Rule | Owner | Status |
|---|---|---|---|
| 1.1 | Every PC-side save goes through `windowsSafeFileName` (`lib/app/windows_safety.dart`): last segment only, no `<>:"/\|?*`, control or bidi characters, no leading dots, no trailing dots or spaces, no reserved names, at most 180 characters. | B | ✅ |
| 1.2 | "Open" is offered only for viewer types (`isSafeToOpen`: pictures, video, audio, PDF, text, Office without macros). Everything else is revealed in Explorer only. The decision is made on the sanitized name. | B | ✅ |
| 1.3 | Write Mark-of-the-Web (`:Zone.Identifier`, `ZoneId=3`) on every file received from the phone (shares, screenshots, Files downloads, recordings pulled from the phone) **before** its final rename, so SmartScreen and Office Protected View apply. `crates/conduit-ffi/src/share.rs`, `crates/conduit-vfs/src/transfer.rs` under `cfg(windows)`. | A | ⬜ |
| 1.4 | Open and reveal through `ShellExecuteExW` / `SHOpenFolderAndSelectItems` (a Rust API) instead of `explorer.exe` arguments, which split `/select,` paths on commas. | A then B | ⬜ |
| 1.5 | The same sanitizer in Rust for any name the core writes (one shared rule set, mirrored by tests on both sides). The rules exist (`rust/host/src/names.rs`, same examples as the Dart tests); the core does not use them yet. | A | ⬜ |

## 2. Starting other programs

| # | Rule | Owner | Status |
|---|---|---|---|
| 2.1 | Never start a Windows tool by bare name: CreateProcess searches the app folder and the current folder first. Use `systemTool()` / `explorerExe` (`%SystemRoot%`, validated). | B | ✅ (5 call sites) |
| 2.2 | `adb.exe` / `scrcpy.exe`: prefer the bundled copies; skip relative, empty and network `PATH` entries. `windows/rust/host/src/adb.rs` (scrcpy: 2.3) | A | ✅ |
| 2.3 | Same for `lib/scrcpy/scrcpy_locator.dart` (bundle first; PATH only absolute local folders). | B | ✅ |
| 2.4 | `SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_APPLICATION_DIR \| LOAD_LIBRARY_SEARCH_SYSTEM32)` first thing in `wWinMain`; link with `/DEPENDENTLOADFLAG:0x800`. The portable zip unpacks into its own folder, never loose into Downloads. | A | ⬜ |
| 2.5 | Put the app in a Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` so adb and scrcpy never outlive a crash. Only our children go in, not the app, or a browser opened from Conduit would close with it. adb: done (`rust/host/src/proc.rs`). scrcpy is started by the UI and joins through `attach_pid` (A5). | A | ⬜ |
| 2.6 | Dart `Process.start/run`: default mode only; never `runInShell: true`, `detached`, `detachedWithStdio` or `inheritStdio`. Argument arrays only. | A + B | ✅ (existing code complies) |

## 3. Secrets and local data

| # | Rule | Owner | Status |
|---|---|---|---|
| 3.1 | Pairing/session secrets: `CRED_PERSIST_LOCAL_MACHINE` (not enterprise/roaming) via `CredWriteW`, or DPAPI CurrentUser with app entropy under `%LOCALAPPDATA%`. Document the remaining same-user risk honestly (Windows has no per-app secret ACL). `windows/rust/host/src/creds.rs` (entries of earlier builds are moved over; the risk is described there) | A | ✅ |
| 3.2 | `settings.json`, the app-icon cache and any cache live in `%LOCALAPPDATA%\Conduit`, not Roaming. No phone serial in settings (`conduit.wirelessScrcpy.armedSerialNo` moves to the credential store). Icon cache file names are hashed, not package names. Folder: done (`rust/host/src/prefs.rs`); serial and icon names are open. | A + B | ⬜ |
| 3.3 | Opt out of Windows Error Reporting dumps (`WerAddExcludedApplication` / `WerSetFlags`, `SetErrorMode`), so no memory with phone content lands in `%LOCALAPPDATA%\CrashDumps` or goes to Microsoft. `rust/host/src/crash.rs` does it; the app has to call it at start (A4). | A | ⬜ |
| 3.4 | Test fixtures use obviously fake values only: serials like `TESTSERIAL00001`, addresses from the documentation ranges (`192.0.2.x`), or textbook private ones (`10.0.0.2`, `172.16.0.20`) where the code under test accepts private addresses only. | A | ✅ (`rust/host`; Track B files: see `PORTING-STATUS.md`) |
| 3.5 | **A new pairing gives nothing before "Codes match".** The PC keeps the finished pairing in memory (`rust/host/src/hold.rs`): not saved, not connected, wiped on cancel, on a newer attempt and after 120 s. `confirm_pairing` is the only function that saves one. Over USB the phone holds it too (`HeldPairing.kt`, 150 s) and accepts this PC only after the confirm; a phone app that cannot hold is refused, never paired the old way. **Left open:** after a link or QR pairing the *phone* saves this PC at once, as for the Mac and Linux apps, so a wrong computer that used the link has access until the phone's user taps Unpair. | A + B | ✅ on the PC; phone side: USB only |

## 4. Clipboard

| # | Rule | Owner | Status |
|---|---|---|---|
| 4.1 | Every write of phone content sets **all three**: `ExcludeClipboardContentFromMonitorProcessing`, `CanIncludeInClipboardHistory = 0`, `CanUploadToCloudClipboard = 0`, for text **and** images . A Windows-only test reads the formats back, on a clipboard of its own. `windows/rust/host/src/clipboard.rs` | A | ✅ |
| 4.2 | On quit and on unpair, clear the clipboard if it still holds our own write (a marker checked under the clipboard lock; a sequence number leaves a gap). One-time codes copied from alerts clear after 45 s. The API is there (`clear_if_ours`, `set_one_time_code`); unpair calls it (`forget_phone`); the call on quit is open (A4). | A (API) + B (calls) | ⬜ |

## 5. What other users and programs on the PC can reach

| # | Rule | Owner | Status |
|---|---|---|---|
| 5.1 | Loopback is shared by every user and session on Windows (RDP, fast user switching). The ADB bridge proxy (`crates/conduit-transport/src/bridge.rs`) checks that the connecting process belongs to the same user SID (`GetExtendedTcpTable` → PID → token) and refuses others. Same for any future local listener or IPC. | A | ⬜ |
| 5.2 | Document that the adb server (`127.0.0.1:5037`) and `adb forward` ports are reachable by other local users; the tunnel's v3 mutual auth protects the session itself. | A | ⬜ |
| 5.3 | Single instance: SID-scoped mutex name (or a private namespace), and before bringing a window forward check that it belongs to our own executable. `windows/windows/runner/main.cpp` | A | ⬜ |
| 5.4 | The QR pairing listener and mDNS: bind one chosen LAN interface for ≤ 120 s (as on the Mac) and explain the Windows Firewall prompt in the UI instead of letting "Allow" create a permanent broad rule. | A + B | ⬜ |

## 6. What is on screen

| # | Rule | Owner | Status |
|---|---|---|---|
| 6.1 | Alerts stay in-app overlay windows; never Windows toasts with content (Action Center keeps toast text). Optional generic toast takes `GenericToastKind` only. | A + B | ✅ (contract enforces) |
| 6.2 | Overlay windows that show alert text or codes call `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` so Windows Recall, screen sharing and screenshots do not record them. Optional for the Alerts list (setting). | A (API) + B (use) | ⬜ |
| 6.3 | The tray tooltip and jump list never contain phone content. | A + B | ✅ (current tooltip: model, route, battery) |

## 7. adb and the phone

| # | Rule | Owner | Status |
|---|---|---|---|
| 7.1 | When a phone serial is pinned, use only that serial; never fall back to "the only phone with the companion" (`windows/rust/src/api/phone_apps.rs`). Honour `CONDUIT_PHONE_SERIAL` / `ANDROID_SERIAL`. `adb::paired_phone`. | A | ✅ |
| 7.2 | Wireless scrcpy follows root rule 3: arm or reuse **5555**, never move adbd to another port, never run `adb usb` / close 5555 on disarm. Fix `windows/rust/src/api/adb_bridge.rs`, `lib/scrcpy/wireless_scrcpy.dart` (`windows/CLAUDE.md` is fixed). | A (Rust, CLAUDE.md) + B (Dart) | ⬜ |

## 8. Build and release

| # | Rule | Owner | Status |
|---|---|---|---|
| 8.1 | Every GitHub Action pinned by commit SHA, `permissions: contents: read`. | A | ✅ (windows job) |
| 8.2 | `persist-credentials: false` on every checkout. | A | ✅ |
| 8.3 | `fetch-scrcpy-windows.ps1` fails closed for any version/arch without a pinned SHA-256 (no trusting `SHA256SUMS.txt` from the same server). | A | ⬜ |
| 8.4 | Manifest declares `requestedExecutionLevel level="asInvoker"`; installer is per-user, no admin. | A | ⬜ |
| 8.5 | Signed releases (SignTool), a Windows release job with `SHA256SUMS`, and an opt-in "remove my data" step in the uninstaller (credential, settings, caches). | A | ⬜ |
