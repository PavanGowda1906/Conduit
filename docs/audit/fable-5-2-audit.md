# Conduit v2: engineering and defensive security audit

- **Date:** 2026-12-06
- **Commit:** `79079a8` on `ui/pixelos-expressive`
- **Reviewer:** Claude Fable 5.2 (read-only static review)
- **Scope:** `crates/`, `macos/Conduit/` (not `Generated/`), `android/`, `scripts/`, `.github/workflows/`

## Method and limits

- Static reading only. Nothing was built, run or tested, and no `adb` command was issued. No finding below was reproduced at runtime.
- Findings are **confirmed by reading** unless the text says **plausible** or **inferred**, which means the claim rests on platform behaviour and needs a device or runtime check.
- The trust-boundary code was read in full: the AEAD, handshake and pairing code in Rust and Kotlin, the phone listener and `LanAccessGuard`, both key stores, both path jails, and the WebDAV auth, HTTP and dispatch layers. The rest was covered by four parallel review passes; every High and Medium citation from those passes was re-opened against the source before being included. Low findings and the section 4 cut list are reported by those passes and were spot-checked, not all re-opened.
- Not read line by line: the Android `ui/` Compose files (about 3,100 lines, grep only), the macOS `UI/` views beyond the lines cited, `ScrcpyConfig.swift`, and `rtt_probe.rs` beyond its Keychain and serial handling.
- Items already tracked in `docs/HANDOFF.md` sections 7 and 10 are not repeated. Where a finding goes deeper than a tracked item, the item is named.
- Two tracked items were found already fixed: `resolve_phone_serial` now verifies every candidate (`crates/conduit-transport/src/hooks.rs:114-123`), and a failed `notif.list` resync is retried with backoff (`crates/conduit-transport/src/notifications/feed.rs:72-80`).

---

## 1. Executive verdict

**Security posture.** No path was found that reaches data or code execution without the pairing key, so there is no Critical finding. No defect was found in the v3 handshake, key schedule, nonce handling, direction separation, constant-time compares or frame bounds in either the Rust or the Kotlin implementation. That is a statement of coverage, not a guarantee: nothing was fuzzed or run.

The defects are around the cryptographic core:

1. **Pairing is the soft spot.** A scanned QR replaces a working pairing with no confirmation on either device, the SAS is shown only after the key is stored, and a failed or cancelled attempt can still overwrite the Keychain. The unexplained Keychain rewrite in HANDOFF 8.3 is consistent with this.
2. **The phone trusts loopback completely.** Connections from `127.0.0.1` are never throttled, each one gets a thread and a Keystore decrypt, and one pre-auth path allocates up to 9 MiB per connection. Any installed app with INTERNET can use this to crash the companion.
3. **Wireless Mode has no notion of a trusted network.** The phone listens on every interface, including cellular, on every network it joins, and advertises a stable identifier over mDNS. The Mac dials the Wi-Fi router and stale addresses on port 27777 on any network.
4. **Secret hygiene does not meet hard rule 1.** The session key is never zeroized in `conduit-transport` or `conduit-ffi`, is copied for every metadata read in Swift, and the probe workflow can leave `/usr/bin/security` permanently trusted for the Keychain item.
5. **The release pipeline has no signer continuity.** Each release APK is signed with a throwaway key generated on the CI runner.

**Code health.** In the Rust crates no `unsafe`, no non-test `unwrap` and no unbounded decoder was found. The newest code (USB upgrade engine, WebDAV MOVE/COPY) carries the correctness defects, including two data-loss paths. The Swift and Kotlin layers have real lifecycle races at session boundaries and a moderate amount of dead and duplicated code (section 4). `CompanionService.kt` and `AppDelegate.swift` are god objects, but the concrete defects are elsewhere.

**Top 5 fixes, in strict priority order**

| # | Fix | Findings |
|---|---|---|
| 1 | Make pairing transactional: confirm before replacing, gate the save on a SAS "codes match" step, save only after the cancel check, serialise Keychain writes, and run the full credentials-changed path on the phone for both pairing flows | F-01, F-02, F-10 |
| 2 | Keep the R8-stripped `ShellContext` hooks and give releases a real signing key with tag-derived versions | F-03, F-04 |
| 3 | Bound the phone's pre-auth surface: cap handshake frames on the paused path, cap concurrent loopback handshakes, cache the secret, and accept LAN sockets only on Wi-Fi or hotspot interfaces | F-06, F-07, F-08 |
| 4 | Fix the WebDAV MOVE/COPY data-loss paths and add the busy guard to them | F-11, F-12, F-13 |
| 5 | Close the lifecycle crashes and leaks at session end: `InterruptedException` on the RPC worker, stream starts that outlive their session, and the Bonjour resolver teardown | F-15, F-16, F-05 |

---

## 2. Findings table

Pillars: **Sec** = security and privacy (pillar 1), **Bug** = correctness and concurrency (pillar 2). Pillar 3 items (dead and redundant code) are listed in section 4 and pillar 4 items (architecture and optimization) in section 5; they are not given F-numbers. The attacker or trigger is stated in each detailed finding.

| ID | Pillar | Severity | Layer | File:Line | Issue |
|---|---|---|---|---|---|
| F-01 | Sec | High | macOS, Android | `macos/Conduit/PairingController.swift:208-219`; `android/.../QrPairActivity.kt:436-469` | QR pairing replaces an existing pairing with no confirmation; SAS is display-only; key saved before the cancel check |
| F-02 | Bug | High | macOS | `macos/Conduit/SessionSecretStore.swift:73-90,153-164`; `macos/Conduit/AppDelegate.swift:199-204` | Unserialised Keychain read-modify-write can resurrect an unpaired key or overwrite a new pairing |
| F-03 | Bug | High | Android | `android/app/proguard-rules.pro:1-4`; `android/.../ShellContext.java:34-61` | R8 removes the clipboard agent's hidden `ContentResolver` hooks in `optimized` and `release` builds |
| F-04 | Sec | High | CI | `.github/workflows/release.yml:48`; `android/app/build.gradle.kts:15-16,29` | Shipped APK signed with a per-run throwaway debug key; version fixed at 1 / 0.1.0 |
| F-05 | Bug | Medium | macOS | `macos/Conduit/LanDiscoveryController.swift:212-216,221,315` | `DnssdServiceResolver.cancel()` races its own deallocation, so teardown can be skipped and the `DNSServiceRef` leaks |
| F-06 | Sec | Medium | Android | `android/.../CompanionService.kt:443` | Paused path reads a pre-auth frame with the 9 MiB default cap |
| F-07 | Sec | Medium | Android | `android/.../CompanionService.kt:397-427,467`; `LanAccessGuard.kt:48,76` | Loopback connections are unthrottled: unbounded threads and Keystore decrypts before auth |
| F-08 | Sec | Medium | Android | `android/.../CompanionService.kt:367,396-407` | Wildcard bind is filtered by source address only, so cellular and other interfaces are exposed |
| F-09 | Sec | Medium | Android | `android/.../LanAccessGuard.kt:40-43,57-60` | Two global unauthenticated slots plus a 256-entry LRU let a LAN peer deny Wi-Fi connections |
| F-10 | Sec | Medium | Android | `android/.../PairingSessionManager.kt:82-95` | Code pairing does not revoke the ADB bridge, close bridge sessions, clear the guard or rebind |
| F-11 | Bug | Medium | Rust | `crates/conduit-webdav/src/dav.rs:755-764,793,804` | MOVE/COPY with overwrite deletes the destination before the fallible second step |
| F-12 | Bug | Medium | Rust | `crates/conduit-webdav/src/dav.rs:741,760` | MOVE/COPY onto an ancestor of the source recursively deletes the source |
| F-13 | Bug | Medium | Rust | `crates/conduit-webdav/src/dav.rs:474,559,670-679` | COPY, MOVE-from-metadata and LOCK-create write in chunks without the busy guard |
| F-14 | Bug | Medium | Rust | `crates/conduit-transport/src/bridge.rs:470-477` | ADB bridge handshake has no timeout and blocks the accept loop |
| F-15 | Bug | Medium | Android | `android/.../CompanionSession.kt:176,189-194,213-224`; `ConduitInputAccessibilityService.kt:80` | `InterruptedException` on the RPC worker is uncaught and kills the process |
| F-16 | Bug | Medium | Android | `android/.../CompanionSession.kt:269,279,308-311` | Camera, mirror and screenshot-watch starts are not re-checked against `close()` |
| F-17 | Sec | Medium | Android, macOS | `android/.../ShareHandoffActivity.kt:93-106`; `macos/Conduit/HandoffController.swift:78-81` | Any phone app can push files into the Mac's Downloads through the exported share target, with no click on either side |
| F-18 | Sec | Medium | Android | `android/.../AdbBridgeController.kt:78-89` | The phone's Wireless scrcpy kill switch does not latch; the Mac can re-enable it over Wi-Fi |
| F-19 | Sec | Medium | macOS | `macos/Conduit/LanDiscoveryController.swift:712-722` | Mac dials the Wi-Fi gateway and stale addresses on any network (conflicts with hard rule 1) |
| F-20 | Sec | Medium | Android | `android/.../NsdAdvertiser.kt:33-36` | Full peer id advertised over mDNS on every network: stable cross-network identifier |
| F-21 | Sec | Medium | Rust, macOS | `crates/conduit-transport/src/config.rs:57`; `manager.rs:160,208`; `bridge.rs:204,728`; `crates/conduit-ffi/src/pairing.rs` (records) | Session key never zeroized in transport or FFI; Swift copies it for metadata reads |
| F-22 | Sec | Medium | Rust (probe) | `crates/conduit-ffi/examples/rtt_probe.rs:133-134`; `macos/Conduit/SessionSecretStore.swift:153` | Probe reads the key through `/usr/bin/security`; "Always Allow" persists across re-pairing |
| F-23 | Bug | Medium | macOS | `macos/Conduit/AppDelegate.swift:25-27`; `macos/Conduit/MountManager.swift:117-124,246` | Unpair runs a blocking unmount (up to 15 s) on the main actor |
| F-24 | Bug | Medium | macOS | `macos/Conduit/WirelessMediaController.swift:222-226` | A stale stream-start failure resets the next stream locally and orphans it on the phone |
| F-25 | Bug | Medium | macOS | `macos/Conduit/WirelessScrcpyController.swift:307-316,364-378` | Bridge teardown races the reconnect it triggers |
| F-26 | Bug | Medium | macOS | `macos/Conduit/HandoffController.swift:46-51,158-164` | A handoff toast re-shown after `closePanel()` cannot be dismissed |
| F-27 | Sec | Medium | Android | `android/.../WirelessCameraStreamer.kt:91-104`; `CompanionService.kt:298-327` | Wireless camera has no phone-side consent, switch or notification state |
| F-28 | Bug | Medium | Android | `android/.../NotificationRelayService.kt:58,76-81` | Other apps' notification extras are unparcelled unguarded on the main thread |
| F-29 | Bug | Medium | Android | `android/.../CompanionService.kt:227` | `startForeground` in `onStartCommand` is unguarded on a sticky restart |
| F-30 | Sec | Medium | Scripts | `scripts/build-scrcpy.sh:45,48,74-77,93` | scrcpy pinned to a mutable tag; `scrcpy-server` taken from Homebrew unverified and not version-matched |
| F-31 | Sec | Medium | CI | `.github/workflows/ci.yml:33,38,42,78`; `release.yml:44,69,74,78` | Third-party actions on mutable refs in the jobs that build shipped binaries |
| F-32 | Sec | Medium | macOS, CI | `macos/project.yml:45`; `scripts/run-macos.sh:107`; `release.yml:104` | Hardened runtime off and no entitlements |
| F-33 | Sec | Medium | Scripts | `scripts/probes/pc-mode-probe.sh:24,48,61` | Probe accepts any serial and writes settings without proving it is the paired phone |
| F-34 | Bug | Medium | Scripts | `scripts/probes/pc-mode-probe.sh:76-94,377-378` | Settings restore can be interrupted or fail silently; one scrcpy pid is untracked |
| F-35 | Bug | Medium | Scripts | `scripts/scrcpy-runtime-rotation.patch:29-47,83-91,100-102` | Rotation patch: collapsed signals, 10 Hz polling in every session, early-signal kill |
| F-36 | Bug | Low | Rust | `crates/conduit-transport/src/manager.rs:1049-1055,753-757` | Mode change during upgrade finish lands on USB in Wi-Fi Only |
| F-37 | Bug | Low | Rust | `crates/conduit-transport/src/manager.rs:890-891,1015` | USB session that starts with presence already Absent misses fast failover |
| F-38 | Bug | Low | Rust | `crates/conduit-transport/src/manager.rs:926` | Abandoned calls keep `calls_out` true and stall upgrades for 2 s each attempt |
| F-39 | Bug | Low | Rust | `crates/conduit-transport/src/manager.rs:1084-1088` | A user ping in flight is aborted by a successful upgrade |
| F-40 | Bug | Low | Rust | `crates/conduit-transport/src/manager.rs:960,978-982` | Inline `f.await` blocks the command loop up to 5 s; drain cap drops queued frames |
| F-41 | Bug | Low | Rust | `crates/conduit-transport/src/bridge.rs:501,539-540,575-577,415` | Bridge: no write timeout, full queue blocks instead of dropping, streams removed without `Close`, accept errors spin |
| F-42 | Bug | Low | Rust | `crates/conduit-transport/src/hooks.rs:265,271` | Companion state check fails open and starts the service when the state is unknown |
| F-43 | Sec | Low | Rust | `crates/conduit-transport/src/hooks.rs:77-79,170-173`; `clipboard.rs:118-121` | USB hook serial validation accepts `host:port` serials (three copies) |
| F-44 | Sec | Low | Rust | `crates/conduit-transport/src/pairing.rs:208,215` | Any failed connection counts toward the pairing lockout; TTL can overrun |
| F-45 | Sec | Low | Rust | `crates/conduit-webdav/src/dav.rs:188-190` | WebDAV has no body I/O timeout; 64 idle sockets pin every slot without credentials |
| F-46 | Bug | Low | Rust | `crates/conduit-vfs/src/transfer.rs:120,153,213-219`; `cache.rs:121` | Fixed `.conduit-part` name, follows symlinks, left behind on failure; dropped upload leaks the staged write |
| F-47 | Bug | Low | Rust | `crates/conduit-webdav/src/junk.rs:64,88,128`; `dav.rs:720-725` | `MetaStore` bounds bytes only; `copy_tree` trusts phone-supplied names |
| F-48 | Bug | Low | Rust | `crates/conduit-protocol/src/clipboard.rs:248`; `rpc.rs:171-178` | Echo guard `last` never expires; `HelloInfo::decode` rejects a longer tail |
| F-49 | Bug | Low | Rust | `crates/conduit-transport/src/usb_watch.rs:244`; `crates/conduit-ffi/src/adb_bridge.rs:113-124` | `pm path` awaited inline delays unplug detection; `start_adb_bridge` check-then-act race |
| F-50 | Sec | Low | Android | `android/.../CompanionService.kt:228-230,239-256` | `EXTRA_USER_START` is trusted from any DUMP holder and undoes "Conduit off" |
| F-51 | Bug | Low | Android | `android/.../TelemetryBridge.kt:576-578,612-623`; `QrPairActivity.kt:199,449` | `RejectedExecutionException` after executor shutdown (two sites) |
| F-52 | Bug | Low | Android | `android/.../ClipboardBridge.kt:149`; `ShareHandoffActivity.kt:32-34` | Unbounded `coerceToText` on the main thread; unguarded unparcel of share extras |
| F-53 | Bug | Low | Android | `android/.../CompanionSession.kt:52,88-89` | Full RPC queue blocks the reader, so PING goes unanswered; queue bounded by count only |
| F-54 | Bug | Low | Android | `android/.../CompanionService.kt:927,987`; `DesktopActivity.kt:32-34` | `close()` on the main thread; exported `DesktopActivity` swallows Back on the phone display |
| F-55 | Bug | Low | Android | `android/.../MediaStoreBridge.kt:80-81`; `H264SurfaceEncoder.kt:93-101`; `ClipboardBridge.kt:205-213` | Full count query per page; encoder surface leak; writer thread per `openFile` |
| F-56 | Bug | Low | macOS | `macos/Conduit/ScrcpySessionManager.swift:329-341,371-376` | scrcpy exit-before-registration leaves a zombie session |
| F-57 | Bug | Low | macOS | `macos/Conduit/FileBrowserStore.swift:159-178,402-404,444-446` | Shared `isTransferring` flag; no load generation; unbounded paging |
| F-58 | Sec | Low | macOS | `macos/Conduit/ScreenshotHandoffController.swift:219-243`; `Helpers/HandoffHelpers.swift:54-58` | Screenshot Save bypasses the sanitiser and quarantine; Open denylist is incomplete |
| F-59 | Sec | Low | macOS | `macos/Conduit/SessionSecretStore.swift:149`; `macos/Conduit/AppCatalogStore.swift:95-102` | `kSecAttrAccessible` likely ignored on the file keychain; app-icon cache survives unpair |
| F-60 | Bug | Low | macOS | `macos/Conduit/PairingController.swift:75,161`; `AdbRunner.swift:37,68-70`; `PhoneAppLauncher.swift:35-51` | `hostName` lookup on main; blocking sleeps on the cooperative pool; launcher has no timeout |
| F-61 | Bug | Low | Scripts | `scripts/probes/perf-baseline.sh:4,155,172-174,244-255`; `scripts/run-macos.sh:125,128`; `scripts/build-scrcpy.sh:33,37` | `sizes` aborts under errexit; header claims read-only; `pkill -f` hits other checkouts; stale helper bundled after fallback |
| F-62 | Sec | Low | CI, build | `android/gradle/wrapper/gradle-wrapper.properties:3`; `release.yml:18,154`; `README.md:35` | No wrapper checksum; `v*` tag trigger on any branch; first-launch instructions stale for un-notarized builds |

---

## 3. Detailed findings (High and Medium)

### F-01 QR pairing replaces an existing pairing with no confirmation (High, Sec)

- **Location:** `macos/Conduit/PairingController.swift:208-219` and `:95`; `macos/Conduit/PairingQRPanel.swift:460-496`; `android/app/src/main/java/com/conduit/companion/QrPairActivity.kt:436-437,455-469`.
- **Attacker:** anyone who can see the QR during its 120 s lifetime (screen share, photo, a second phone in the room), or someone who shows the user a QR to scan. It also fires by accident.
- **Defect:**
  - On the Mac, `SessionSecretStore.save` runs inside the detached task right after `awaitResult()` (`:209-215`). The check `guard gen == qrGeneration, !qrCancelledByUser` comes afterwards (`:219`).
  - There is no "already paired" check on the QR path. The old key is destroyed by the save.
  - The SAS is shown after the key is stored and the tunnel reconnect has started. The completed view has one `Done` button and no "codes don't match" action.
  - The phone does the same: the first decoded QR overwrites the stored key, turns Wireless Mode on durably and rebinds on all interfaces.
- **Impact:** the Mac silently re-pairs to whichever device scanned first. From then on it accepts that device's notifications, shares and screenshots, and pushes its clipboard to it when Auto-Sync Clipboard is on. A cancel at the wrong moment leaves the Keychain on the new phone while the live client stays on the old one. HANDOFF 8.3 records the Keychain item being rewritten to another Android device with no root cause; the code offers no barrier to that, so this finding is consistent with it but does not prove it.
- **Fix:**
  1. Return the result from the detached task and call `save` only after the generation and cancel check.
  2. When a pairing exists, ask before replacing it, on both devices.
  3. Hold the new credentials in memory until the user presses "Codes match" on the Mac; discard on "Don't match" or timeout.
  4. Keep the previous key until the first successful v3 handshake with the new one.

### F-02 Keychain read-modify-write race (High, Bug)

- **Location:** `macos/Conduit/SessionSecretStore.swift:73-90` (`updateLastLanHost`), `:153-164` (`save`), `:174-187` (`unpair`); caller `macos/Conduit/AppDelegate.swift:199-204`.
- **Trigger:** plain bug. A Wi-Fi route comes up near an Unpair or a re-pair.
- **Defect:** every LAN route-up starts `Task.detached { try? SessionSecretStore.updateLastLanHost(host) }`. That loads the whole payload, key included, and saves it back. Nothing serialises it against `unpair()` or a pairing `save`. In `save`, `SecItemUpdate` returning `errSecItemNotFound` falls through to `SecItemAdd`.
- **Impact:**
  - Unpair deletes the item between the load and the save: the add fallback re-creates the old key. The UI says unpaired, and the next launch reconnects.
  - A new pairing lands in the same window: the stale writer overwrites the new key and peer id with the old ones, which produces `BadProof`.
  - The window is two Keychain calls wide, and far wider while a Keychain prompt is open.
- **Fix:** serialise all store mutations on one queue. In `updateLastLanHost`, use `SecItemUpdate` only (no add fallback) and abort if the stored `peerId` no longer matches the one read. Better, move `lastLanHost` out of the secret payload into UserDefaults so route changes never rewrite the key.

### F-03 R8 removes the clipboard agent's provider hooks (High, Bug)

- **Location:** `android/app/proguard-rules.pro:1-4`; `android/app/src/main/java/com/conduit/companion/ShellContext.java:34-61`.
- **Trigger:** plain bug in the `optimized` and `release` build types, which are the ones installed and shipped.
- **Defect:** `acquireProvider`, `acquireUnstableProvider`, `releaseProvider`, `releaseUnstableProvider` and `unstableProviderDied` override hidden `ContentResolver` methods that are absent from `android.jar`. R8 sees them as unreferenced. The rules file keeps only `ShellClipboardAgent.main`.
- **Evidence:** the local build output `android/app/build/outputs/mapping/optimized/usage.txt:24957-24967` lists all five methods and `ShellContext.externalProvider` as removed.
- **Impact (inferred, not run):** any provider access from the shell agent throws `AbstractMethodError`. That covers image clips (`ShellClipboardAgent.kt:211`, `openInputStream`) and the provider-backed clipboard path. It is an `Error`, so the agent's `RuntimeException` catch does not stop it; the agent dies and the Mac relaunches it in a loop.
- **Fix:** add `-keepclassmembers class com.conduit.companion.ShellContext$1 { *; }` and `-keepclassmembers class com.conduit.companion.ShellContext { *; }`. Add a build check that greps `usage.txt` for `ShellContext`.

### F-04 Release APK signed with a throwaway key (High, Sec)

- **Location:** `.github/workflows/release.yml:48`; `android/app/build.gradle.kts:29` (`signingConfig = signingConfigs.getByName("debug")`), `:15-16` (`versionCode = 1`, `versionName = "0.1.0"`).
- **Attacker:** anyone able to substitute the download; there is no signer to compare against.
- **Already documented:** the workflow header (`release.yml:6-8`) states the throwaway key as a known limitation, and HANDOFF Task 16 lists optional release signing. What is added here is the consequence for authenticity, the fixed version code, and the link to the clipboard agent.
- **Defect:** the runner has no debug keystore, so AGP generates a new key on every run. Every release has a different signer and the same version code.
- **Impact:** no in-place update (each release needs an uninstall, which drops pairing). Users cannot tell a substituted APK from a real one. The only integrity anchor is a checksum file produced by the same run. The Mac also executes this APK's code as the adb shell user through the clipboard agent, so APK authenticity matters beyond the app sandbox.
- **Fix:** add a `release` signing config that reads the keystore from environment variables, decode it from a repository secret behind a protected environment, build `assembleRelease`, and derive `versionName` and `versionCode` from the tag.

### F-05 Bonjour resolver teardown can be skipped (Medium, Bug)

- **Location:** `macos/Conduit/LanDiscoveryController.swift:212-216` (`cancel`), callers `:614-617` and `:689-692`, unretained context `:221` and `:315`, callbacks `:375` and `:398`.
- **Trigger:** `stopBrowser()` on unpair or on the browser restart every pairing runs; a service that vanishes inside the 4 s resolve window. A LAN peer can provoke it by flapping a `_conduit._tcp` advert that copies the phone's public TXT `id`.
- **Defect:** `cancel()` is `queue.async { [weak self] in self?.teardown(emit: false) }`. The caller drops the only strong reference on the main actor right afterwards. Every other closure that could keep the resolver alive also captures it weakly (`start` at `:206-209`, the 4 s timeout at `:247-249`), and the read-source handler captures only the `DNSServiceRef` (`:252-259`). The class has no `deinit`. Whether teardown runs therefore depends on which thread wins.
- **Impact:**
  - When the main actor wins, `DNSServiceRefDeallocate` is never called and the socket to mDNSResponder leaks. This follows from the code.
  - Plausible and narrow: the C callbacks use `takeUnretainedValue()` on the context, so a reply being processed on the queue while the object is released on the main actor touches a freed object.
- **Fix:** capture `self` strongly in `cancel()`'s block so teardown always runs. Use `passRetained` with a balanced release in `teardown`, and add a `deinit` that asserts teardown ran.

### F-06 Paused path allows a 9 MiB pre-auth allocation (Medium, Sec)

- **Location:** `android/app/src/main/java/com/conduit/companion/CompanionService.kt:443`; `ProtocolCodec.kt:99-103`.
- **Attacker:** an installed phone app over loopback (unthrottled, see F-07), or a LAN peer limited to two slots.
- **Defect:** `refusePaused` calls `ProtocolCodec.readFrame(socket.getInputStream())` with the default `MAX_PAYLOAD`. `readFrame` allocates `ByteArray(h.len)` from the header before reading the body. The normal path caps at 256 bytes (`SessionAuth.HANDSHAKE_MAX_PAYLOAD`).
- **Impact:** while the phone is paused, each connection that sends a 12-byte header can pin up to 9 MiB for 3 s. Loopback has no concurrency cap, so a local app can run the companion out of memory.
- **Fix:** `ProtocolCodec.readFrame(socket.getInputStream(), SessionAuth.HANDSHAKE_MAX_PAYLOAD)`.

### F-07 Loopback connections are unthrottled before auth (Medium, Sec)

- **Location:** `android/app/src/main/java/com/conduit/companion/CompanionService.kt:397-427` (thread per connection), `:467` (`keyStore.load()` per connection); `LanAccessGuard.kt:48` (loopback returns before any accounting), `:76` (failures not recorded for loopback).
- **Attacker:** any installed app with INTERNET. It cannot authenticate, but it can connect to `127.0.0.1:27777`.
- **Defect:** loopback is exempt because the Mac's USB path arrives as loopback through `adb forward`. The exemption has no ceiling. Each connection spawns a `conduit-session` thread, reads the key file and performs an Android Keystore AES-GCM decrypt, then waits up to 3 s.
- **Impact:** thread exhaustion and Keystore load from a background app, enough to crash or stall the companion. No confidentiality impact.
- **Fix:** cap concurrent unauthenticated loopback handshakes (for example 4) and reject beyond that. Load and cache the secret once per accept-loop generation instead of per connection, wiping it on rebind.

### F-08 Wildcard listener is filtered by source address only (Medium, Sec)

- **Location:** `android/app/src/main/java/com/conduit/companion/CompanionService.kt:367` (`bind(InetSocketAddress(PORT), 8)`), `:396-407`.
- **Attacker:** a host on any network the phone is attached to whose source address falls in an allowed range. Whether a carrier network hands out `10.0.0.0/8` addresses and lets subscribers reach each other varies; this part is plausible, not verified.
- **Deeper than HANDOFF 6.4**, which documents the wildcard bind and the allowed source ranges but not the missing interface check.
- **Defect:** with Wireless Mode on and paired, the socket binds every interface. Admission checks only `client.inetAddress` against the private ranges. The accepted socket's local address and interface are never checked.
- **Impact:** the pre-auth handshake surface and the two-slot limiter (F-09) are reachable from cellular and VPN interfaces, not only Wi-Fi and hotspot. The pairing key is still required to get further.
- **Fix:** after `accept()`, require `client.localAddress` to belong to an interface that `NetworkAddressHelper` already classifies as LAN (`wlan`, `ap`, `swlan`, `softap`, Ethernet). Close anything else.

### F-09 LAN peer can deny Wi-Fi connections (Medium, Sec)

- **Location:** `android/app/src/main/java/com/conduit/companion/LanAccessGuard.kt:40-43` (LRU eviction at 256), `:57-60` (two global slots).
- **Attacker:** a LAN peer with several addresses. On a subnet larger than a /24 that is trivial.
- **Deeper than HANDOFF 6.4**, which documents the two slots, the lockout schedule and the 256 tracked addresses but not how they combine.
- **Defect:** the two unauthenticated slots are global, not per source. A peer holding two silent sockets for 3 s at a time makes the paired Mac's connect return `REJECT_TOO_MANY_CONCURRENT`. Per-address lockouts apply after five failures, but the failure table is a 256-entry access-ordered LRU, so more than 256 source addresses evict their own lockout records.
- **Impact:** sustained denial of the Wi-Fi route. USB is unaffected. The lockout has no brute-force value against a 256-bit key, so its only real effect is this availability trade.
- **Fix:** one in-flight unauthenticated socket per source address, with a larger global cap (for example 8). Never evict a record that is currently locked out; refuse new sources instead.

### F-10 Code pairing skips the credentials-changed path (Medium, Sec)

- **Location:** `android/app/src/main/java/com/conduit/companion/PairingSessionManager.kt:82-95`. Compare `QrPairActivity.kt:468-469` and `CompanionService.kt:242-256`.
- **Attacker:** the previously paired Mac. Also a plain bug on first pairing.
- **Defect:** `onPersist` saves the new key and calls only `CompanionService.disconnectActiveSession()`. The QR path calls `CompanionService.start(..., credentialsChanged = true)`, which clears the guard, revokes the ADB bridge and rebinds.
- **Impact:**
  - ADB bridge sessions authenticated with the old key keep forwarding to adbd.
  - The bridge switch and armed port carry over to the new Mac, against the code's own comment ("A new pairing never inherits the previous one's bridge switch or port").
  - `bindGeneration` is not bumped, so the accept loop keeps its old `lanEnabled` and `peerId` snapshot and mDNS keeps advertising the old id until a network event.
- **Fix:** in `onPersist`, call `CompanionService.start(appCtx, reloadWireless = true, credentialsChanged = true)`.

### F-11 WebDAV MOVE/COPY deletes the destination first (Medium, Bug)

- **Location:** `crates/conduit-webdav/src/dav.rs:755-764` (pre-delete in `prepare_transfer`), then `:804` (`rename(..., false)`) or `:793` (`write_bytes(..., false)`).
- **Trigger:** plain bug. Tunnel drop, route swap or a 507 between the two steps.
- **Defect:** when the destination exists and Overwrite is allowed, it is deleted before the rename or staged write is attempted. If that second step fails, nothing restores it.
- **Impact:** a document on the phone is lost during a Finder replace or an app's safe-save. On the safe-save path the new content then exists only in the 16 MiB in-memory metadata store.
- **Fix:** for files, drop the pre-delete and pass `overwrite = true` to `rename` and `write_bytes`; the phone's staged commit is atomic.

### F-12 MOVE/COPY onto an ancestor deletes the source (Medium, Bug)

- **Location:** `crates/conduit-webdav/src/dav.rs:741`; `crates/conduit-vfs/src/path.rs:81`.
- **Trigger:** an authenticated WebDAV client or script sending `MOVE /A/b.txt` with `Destination: /A`. Finder does not normally do this.
- **Defect:** `is_within(&dest.path, &src.path)` rejects only "destination inside source". The reverse passes. Overwrite defaults to true, so `:760` runs `delete("/A", recursive = true)`, which removes the source along with everything else under `/A`.
- **Impact:** recursive deletion of a phone directory from one malformed request.
- **Fix:** also return 403 when `is_within(&src.path, &dest.path)`.

### F-13 Staged writes outside PUT lack the busy guard (Medium, Bug)

- **Location:** `crates/conduit-webdav/src/dav.rs:474` and `:559` are the only `busy_guard()` calls; `write_bytes` at `:670-679` and `copy_file` have none.
- **Trigger:** plain bug. A cable is plugged in during a safe-save or a large COPY.
- **Defect:** amendment A1 in HANDOFF 10.2 requires a guard from first chunk to commit. COPY, MOVE from the metadata store and LOCK-create write in several chunks without one. Between chunks no call is pending, so the Wi-Fi to USB upgrade can proceed; the phone discards the old session's staged file and the next `write_chunk` fails.
- **Impact:** failed copy or save, and combined with F-11 the destination is already gone.
- **Fix:** `let _busy = ctx.vfs.busy_guard();` at the top of `move_`, `copy` and the LOCK-create branch.

### F-14 ADB bridge handshake has no timeout (Medium, Bug)

- **Location:** `crates/conduit-transport/src/bridge.rs:470-477`, awaited from `serve` at `:422`.
- **Trigger:** a stalled phone service, or any host that accepts TCP at the phone's LAN address and stays silent.
- **Defect:** only the TCP connect is under `connect_timeout`. The four handshake reads and writes are bare awaits, run inline in the accept loop.
- **Impact:** `serve` parks forever. No further local connection is accepted and `adb connect 127.0.0.1:<port>` hangs until the bridge is stopped.
- **Fix:** wrap lines 470-477 in `tokio::time::timeout(config.connect_timeout, ...)`.

### F-15 `InterruptedException` kills the companion process (Medium, Bug)

- **Location:** `android/app/src/main/java/com/conduit/companion/CompanionSession.kt:176` (`worker.interrupt()`), `:189-194` (`rpcLoop` catches only `IOException` around `handleRpc`), `:213-224` (`handleRpc` catches up to `RuntimeException`); `ConduitInputAccessibilityService.kt:80` (`latch.await(1, SECONDS)`).
- **Trigger:** plain race. The session closes (Wi-Fi drop, pause, USB upgrade swap, unpair) while a mirror tap or swipe RPC is being dispatched.
- **Defect:** `InterruptedException` is neither a `RuntimeException` nor an `IOException`, so it escapes the `conduit-rpc` thread.
- **Impact:** process crash. The tunnel, notification listener and foreground service all drop. The USB upgrade engine now closes sessions routinely, which makes the window more reachable than before.
- **Fix:** catch `InterruptedException` in `rpcLoop` around `handleRpc` and return; also catch it in the accessibility dispatch and return false.

### F-16 Stream starts outlive their session (Medium, Bug)

- **Location:** `android/app/src/main/java/com/conduit/companion/CompanionSession.kt:269`, `:279`, `:308-311`. Lines `:371-383` already do the re-check for other calls.
- **Trigger:** plain race. The session ends while `camera_start`, `mirror_start` or `set_screenshot_watch(true)` is in flight.
- **Defect:** `close()` calls `media.sessionClosed(this)` once. A start already past that point installs a stream owned by a dead session, and the reply path returns silently when `aead` is null.
- **Impact:** the camera stays open and encoding (privacy indicator on, battery drain) until another stream replaces it or the service stops. An orphaned screenshot observer keeps emitting to whichever session is current.
- **Fix:** after each of those calls, `if (closed) { media.sessionClosed(this); handoff.sessionClosed(this) }`.

### F-17 Exported share target is a confused deputy (Medium, Sec)

- **Location:** `android/app/src/main/AndroidManifest.xml:106-129` (`exported="true"`, required for a share target); `ShareHandoffActivity.kt:93-106`; `macos/Conduit/HandoffController.swift:78-81`.
- **Attacker:** another installed app that can start an activity while a Mac session is active.
- **Defect:**
  - An explicit `ACTION_SEND` starts the transparent activity with no confirmation.
  - The stream is opened with Conduit's own identity (All Files Access, media permissions), not the sender's grant.
  - The free-space check is skipped when the provider declares no size (`declared > 0 &&`).
  - On the Mac, `.files` shares download immediately; links require a click.
- **Impact:** unsolicited files with attacker-chosen names land in `~/Downloads/Conduit`. Files the sending app could not read itself can be copied to the Mac. Phone storage can be filled (4 GiB per file, 32 files per intent). Nothing flows back to the attacker.
- **Fix:** on the Mac, require a "Save" click for file shares. On the phone, enforce a running total and free-space check while copying, refuse URIs whose authority is Conduit's own, and sweep staging on a timer.

### F-18 Wireless scrcpy kill switch does not latch (Medium, Sec)

- **Location:** `android/app/src/main/java/com/conduit/companion/AdbBridgeController.kt:78-89`; `CompanionSession.kt:236-239`; `MainActivity.kt:183-190`.
- **Attacker:** the paired Mac, or anyone holding the session key on the LAN.
- **Deeper than HANDOFF 5.2**, which describes arming as a cable step with the phone switch on. The code does not enforce either.
- **Defect:** the phone can only revoke. `setEnabled(true)` from the Mac always succeeds, so after a phone-side revoke the Mac can send `set_enabled(true)` and `arm(port)` again over Wi-Fi. `arm` accepts any port in 49152-65535 and the bridge then connects to whatever loopback service listens there.
- **Impact:** the switch presented to the user as a kill switch is advisory. A key holder regains adbd reach without the cable.
- **Fix:** persist a `bridge_user_revoked` latch that makes `setEnabled(true)` return 409 until the user re-enables it on the phone, or accept `set_enabled(true)` and `arm` only on a loopback (USB) session.

### F-19 Mac dials non-paired hosts on any network (Medium, Sec)

- **Location:** `macos/Conduit/LanDiscoveryController.swift:712-716` (gateway always appended), `:717-722` (stale candidates still tried).
- **Attacker:** passive observer or the host at that address. No secret is exposed.
- **Deliberate behaviour with an unstated cost.** HANDOFF 5.1 documents the always-appended gateway as the hotspot fix (mDNS goes quiet on Android hotspots). The finding is that it is not scoped to hotspot links.
- **Defect:** when paired, the Wi-Fi default gateway is always a dial candidate, as are the last known host and the phone's last reported addresses even when they are not on a connected subnet. On a home, office or public network the gateway is the router, and a remembered RFC 1918 address belongs to someone else's device.
- **Impact:** outbound TCP to port 27777 on hosts that are not the paired phone, carrying `AUTH_HELLO` and, if answered, a client proof. That conflicts with hard rule 1 ("zero runtime network calls beyond the paired phone") and marks the Mac as a Conduit client. The unconditional append also makes the `validBonjour.isEmpty` branch in `LanEndpointHelpers.swift:134-135` dead.
- **Fix:** record a network identity (gateway MAC or SSID hash) with each successful LAN session. Offer the gateway and remembered hosts only on a network that matches a previous authenticated session, or when a Bonjour advert with the paired id is present. Drop candidates outside every connected subnet.

### F-20 Stable identifier advertised over mDNS (Medium, Sec)

- **Location:** `android/app/src/main/java/com/conduit/companion/NsdAdvertiser.kt:33-36`.
- **Attacker:** passive observer on any Wi-Fi the phone joins.
- **Defect:** the service name is `Conduit-<first 8 hex of peer id>` and the TXT record carries the full peer id. Both are fixed until the next pairing and are advertised on every network while Wireless Mode is on.
- **Impact:** the phone is trackable across networks, and it announces an open port 27777 to every peer, which invites F-09. It also gives a LAN peer the value needed to spoof adverts (F-05).
- **Fix:** advertise a rotating tag such as `HMAC(session_key, "conduit-nsd" || day)` truncated to 8 bytes, which the Mac can recompute. Longer term, scope Wireless Mode to networks the user has approved.

### F-21 Session key is never zeroized in transport or FFI (Medium, Sec)

- **Location:** `crates/conduit-transport/src/config.rs:57`; `manager.rs:160,208`; `bridge.rs:204,728`; the `session_key: Vec<u8>` fields of `PairedCredentials` and `LanPairingResult` in `crates/conduit-ffi/src/pairing.rs`; `macos/Conduit/TunnelModel.swift:118`; `macos/Conduit/SessionSecretStore.swift:80`.
- **Attacker:** a local process able to read Conduit's memory, or a crash dump.
- **Defect:** `zeroize` is not used anywhere in `conduit-transport`, `conduit-ffi`, `conduit-vfs` or `conduit-webdav`. The long-lived secret is held as a plain `Vec<u8>`, cloned into an `Arc`, and cloned again for every bridge start. In Swift, four launch-time Keychain reads each decode the key into a `Data` that is dropped unwiped; three of them only want the peer id or device name.
- **Impact:** defence in depth only, but hard rule 1 states this as non-negotiable. HANDOFF Task 13 covers part of the Swift side and none of the Rust side.
- **Fix:** hold the secret as `Zeroizing<Vec<u8>>` in `TransportConfig`, `TransportHandle` and `BridgeConfig`. Zeroize the FFI record fields after lowering. Add a metadata-only read to `SessionSecretStore` that wipes the key inside the store, and have `pair(uri:)` return a keyless value.

### F-22 Probe can leave `/usr/bin/security` trusted for the key (Medium, Sec)

- **Location:** `crates/conduit-ffi/examples/rtt_probe.rs:133-134`; `macos/Conduit/SessionSecretStore.swift:153` (`SecItemUpdate` first).
- **Attacker:** any process running as the same user.
- **Deeper than HANDOFF 11**, which documents that the probe reads the item through `/usr/bin/security` but not the lasting access grant.
- **Defect:** the probe reads the Keychain item by spawning `security find-generic-password ... -w`. macOS prompts to allow `security`. If the user chooses "Always Allow", that tool joins the item's access list. `save` updates the item in place, so the grant survives every later pairing.
- **Impact (plausible, depends on the user's prompt choice):** any local process can then print the session key with one command and no prompt.
- **Fix:** on a pairing save, delete and re-add the item so the access list resets. Have the probe print a warning to choose "Allow", not "Always Allow", or have it obtain the key from the app over a private pipe.

### F-23 Unpair blocks the main actor (Medium, Bug)

- **Location:** `macos/Conduit/AppDelegate.swift:25-27`; `macos/Conduit/PairingController.swift:316`; `macos/Conduit/MountManager.swift:117-124,223-228,246`.
- **Trigger:** the user clicks Unpair while the Finder volume is mounted and busy.
- **Defect:** `unmountAll()` is synchronous by design for app termination, but it is also the `onBeforeUnpair` hook. It runs `umount` (5 s) and then `diskutil unmount force` (10 s) behind a semaphore wait.
- **Impact:** up to 15 s of frozen UI. Breaks hard rule 6.
- **Fix:** use the async unmount in the unpair hook and keep `unmountAll()` for termination only.

### F-24 Stale stream-start failure orphans the next stream (Medium, Bug)

- **Location:** `macos/Conduit/WirelessMediaController.swift:222-226` versus the guard at `:217`.
- **Trigger:** plain bug. A fast camera-to-mirror switch, or a start that times out after a retry.
- **Defect:** `started()` checks `pendingKind` and `phase`; `failed()` checks nothing. A late failure from the first start resets the phase to idle for the second. When the second start succeeds, it is ignored and no stop is sent.
- **Impact:** the phone keeps capturing and streaming while the Mac shows idle and has released the route hold.
- **Fix:** give each `begin()` a generation token that both `started` and `failed` check. Send a stop for any stream state that arrives while idle.

### F-25 Bridge teardown races its own reconnect (Medium, Bug)

- **Location:** `macos/Conduit/WirelessScrcpyController.swift:307-316,364-378`.
- **Trigger:** the phone's Wi-Fi address changes while the bridge is up.
- **Defect:** `teardownBridge` clears `bridgeSerial` before an `adb disconnect` that can take 5 s, and does not set `busy`. Any `update()` in that window starts a new bridge. The first teardown then resumes, stops the new proxy and clears the crash-cleanup record.
- **Impact:** the new connection fails and backs off for 30 s.
- **Fix:** run teardown under `busy = .disarming`, or capture and stop the specific bridge instance.

### F-26 Orphaned handoff toast cannot be dismissed (Medium, Bug)

- **Location:** `macos/Conduit/HandoffController.swift:46-51`, `:158-164`, `:325-334`; `macos/Conduit/HandoffToastPanel.swift:247-264`.
- **Trigger:** a tunnel drop or a second share while files are being received.
- **Defect:** `closePanel()` or a newer toast orphans the receive toast. When the download ends, `finishReceive` calls `toast.show(autoDismiss:)` on the orphan. Both the timer and the close button route through `onDismiss`, which returns early because the toast is no longer `self.panel`.
- **Impact:** both dismiss paths are dead (confirmed). The panel likely stays on screen until quit (plausible).
- **Fix:** in `finishReceive`, return if `toast !== panel`; or make `onDismiss` always hide the toast it belongs to.

### F-27 Wireless camera has no phone-side consent or indication (Medium, Sec)

- **Location:** `android/app/src/main/java/com/conduit/companion/WirelessCameraStreamer.kt:91-104`; `CompanionService.kt:298-327`.
- **Attacker:** the paired Mac or a session-key holder.
- **Defect:** mirror needs per-session consent, input needs an accessibility opt-in, and the bridge has a switch. Camera needs only the CAMERA grant, which QR pairing already requests. The ongoing notification text never reflects an active camera stream.
- **Impact:** camera capture can start with only the OS indicator dot. Silent start depends on the app's while-in-use state (plausible); the missing notification state is confirmed.
- **Fix:** show the active stream in `buildNotification()` with a Stop action, and add a phone-side "Allow Phone Camera" preference that defaults to off.

### F-28 Notification extras are unparcelled unguarded (Medium, Bug)

- **Location:** `android/app/src/main/java/com/conduit/companion/NotificationRelayService.kt:58,76-81,121`.
- **Attacker:** another installed app that can post notifications.
- **Defect:** `toRecord` reads `extras.getCharSequence(...)` with no catch. A posting app can place a Parcelable of an unknown class under those keys.
- **Impact (plausible):** `BadParcelableException` on the main thread in `onNotificationPosted`, which crashes the process, and a 500 for every `notif.list` while that row exists.
- **Fix:** wrap `toRecord` in `runCatching` and skip the row, in both `onNotificationPosted` and `snapshot`.

### F-29 `startForeground` is unguarded on sticky restart (Medium, Bug)

- **Location:** `android/app/src/main/java/com/conduit/companion/CompanionService.kt:227`. `setStreamingType` at `:158-170` already catches the same exceptions.
- **Trigger:** the system restarts the `START_STICKY` service from the background after an OEM or low-memory kill.
- **Defect:** on Android 12 and later that call can throw `ForegroundServiceStartNotAllowedException`.
- **Impact (plausible):** crash loop on restart instead of a clean stop.
- **Fix:** catch `IllegalStateException` and `SecurityException`, call `stopSelf(startId)` and return `START_NOT_STICKY`.

### F-30 scrcpy supply chain is unpinned (Medium, Sec)

- **Location:** `scripts/build-scrcpy.sh:45,48` (tag clone and tag-only reuse check), `:74-77,93` (server jar from Homebrew).
- **Defect:** goes deeper than HANDOFF 7.4 item 20. The source is cloned by tag with no commit hash, then built, bundled and signed. The `scrcpy-server` jar is copied from whatever Homebrew has installed, with no checksum and no version check.
- **Impact:** a re-pointed tag ships in the app. When Homebrew moves past 5.0.1, the bundled client and server mismatch and every bundled-client session fails. The jar runs as the adb shell user on the phone.
- **Fix:** pin a commit hash and compare `git rev-parse HEAD` after clone and on reuse. Pin the upstream server jar's SHA-256, or build the jar from the pinned source.

### F-31 Mutable action refs in release jobs (Medium, Sec)

- **Location:** `.github/workflows/ci.yml:33,38,42,78`; `.github/workflows/release.yml:44,69,74,78`.
- **Defect:** `maxim-lobanov/setup-xcode@v1`, `dtolnay/rust-toolchain@stable` (a branch), `Swatinem/rust-cache@v2` and `gradle/actions/setup-gradle@v6` run inside the jobs that produce the APK and DMG.
- **Impact:** a re-pointed ref can alter the shipped artifacts. The release token is not exposed, because the publish job only downloads artifacts.
- **Fix:** pin each action to a full commit hash. Drop the Rust cache from the release job so binaries are not built from a restored `target/`.

### F-32 Hardened runtime is off (Medium, Sec)

- **Location:** `macos/project.yml:45`; `scripts/run-macos.sh:107`; `.github/workflows/release.yml:104`.
- **Attacker:** a same-user process.
- **Defect:** no `--options runtime` on any codesign call and no entitlements file.
- **Impact (plausible, not tested):** `DYLD_INSERT_LIBRARIES` is honoured, so code can be loaded into Conduit and read the session key under Conduit's Keychain access. It also rules out notarization, which is why the release notes' first-launch instructions are stale (F-62).
- **Fix:** add `--options runtime` to the Release codesign calls; test library validation against the Debug dylib before enabling it there.

### F-33 Probe does not prove the serial is the paired phone (Medium, Sec)

- **Location:** `scripts/probes/pc-mode-probe.sh:24,48,61`.
- **Defect:** `SERIAL` is checked against a character class and for `get-state = device` only. There is no `usb:` and `model:` check and no `pm path com.conduit.companion` check, so the script does not meet hard rule 2.
- **Impact:** pointed at a non-phone ADB device, it sends `get-state` and five `settings get` commands before the value check at `:65-67` stops it. Pointed at another Android device, it proceeds to `settings put global`.
- **Fix:** after line 48, require `pm path com.conduit.companion` to print `package:`, require `usb:` and `model:` in the `adb devices -l` row for non-bridge serials, and reject `*:5555`.

### F-34 Probe restore can be skipped (Medium, Bug)

- **Location:** `scripts/probes/pc-mode-probe.sh:76-94`, `:377-378`.
- **Defect:**
  - The INT trap stays armed inside `cleanup`. A second Ctrl-C during its sleeps runs `exit 130` and skips every restore.
  - If the cable was pulled, each restore fails into `/dev/null` and the script exits normally.
  - `launcher_check` stores its scrcpy pid in a local variable that `cleanup` does not kill.
- **Impact:** `enable_freeform_support`, `force_desktop_mode_on_external_displays` and `force_resizable_activities` stay changed, or display 0 stays powered off, with the originals only in scrollback.
- **Fix:** make the first line of `cleanup` `trap '' INT TERM; trap - EXIT`. Write the original values to a file before the first `put`. After restoring, read back and print exact recovery commands on mismatch. Track the pid in `SP`.

### F-35 Rotation patch defects (Medium, Bug)

- **Location:** `scripts/scrcpy-runtime-rotation.patch:29-36,40-47,83-91,100-102`; sender at `macos/Conduit/ScrcpySessionManager.swift:288-292`.
- **Defect:**
  - Standard signals are not queued. The Swift side sends `kill` in a tight loop for multi-step rotation, so two pending SIGUSR1 collapse into one.
  - `SDL_WaitEventTimeout(&event, 100)` replaces `SDL_WaitEvent` in every scrcpy session, not only camera. An SDL error now hits `continue`.
  - The handlers are installed after SDL init; an earlier signal has the default action, which terminates.
  - The pipe has no `FD_CLOEXEC`, so both descriptors leak into spawned `adb` processes.
- **Impact:** a 180° request can rotate 90°. Every mirror, PC Mode and App Window session wakes 10 times a second for its lifetime.
- **Fix:** keep `SDL_WaitEvent` and push an SDL user event from a small thread blocking on the pipe. Send single spaced steps or encode the step count. Set `FD_CLOEXEC` and install the handlers at the top of `main`.

---

## 4. Dead and redundant code cut list

Each zero-reference item was checked with grep across its layer's sources and tests. Line counts are from the cited ranges. `crates/conduit-ffi/src/lib.rs:34` mentions a Windows consumer, so the unused FFI exports are "no Swift caller", not proven dead.

### 4.1 Rust

| Item | Location | LOC |
|---|---|---|
| `pub mod memory` compiled into the production library, used only by tests and `examples/mock_server.rs`; gate behind `cfg(test)` or a `test-util` feature | `crates/conduit-vfs/src/memory.rs:1-409` | 409 out of the shipped library |
| `TransportHandle::subscribe_session_epoch`, `notif_clear` (no caller) | `crates/conduit-transport/src/manager.rs:283-285`; `notifications/rpc.rs:43-46` | 7 |
| Test-only accessors: `MediaQueue::generation` and field, `try_pop`, `adb_bridge_serial`, `clipboard_autosync`, `busy_count` | `media.rs:46-47,154-160,207,212-214`; `clipboard.rs:261-263,288-290`; `manager.rs:297-299` | about 22 |
| Never-constructed variants: `WatcherError::Eof`, `BridgeError::Refused`, `BridgeError::TooManyStreams`; test-only `supervise` | `clipboard.rs:73-74,439-450`; `bridge.rs:80-83` | about 18 |
| Unreachable `None => tokio::spawn(async {})` arms (`runtime` is `None` only in `Drop`) | `crates/conduit-ffi/src/lib.rs:571,588,634,673`; `device.rs:269-272,447-450`; `share.rs:93-96`; `handoff.rs:98-101`; `adb_bridge.rs:76` | about 20 |
| `CachingVfs::clear` (no caller; doc says it is used on reconnect), `MetaStore::forget_under` (alias of `delete`) | `crates/conduit-vfs/src/cache.rs:67-72`; `crates/conduit-webdav/src/junk.rs:122-124` | 9 |
| Unused status constants and helpers: `STATUS_GONE`, `STATUS_PAYLOAD_TOO_LARGE`, `STATUS_INTERNAL`, `supports_session_roles`, `is_permanent`, `is_ready` | `crates/conduit-protocol/src/rpc.rs:25-30,140-142`; `stream.rs:103-105`; `adb_bridge.rs:54-56` | about 15 |
| Unused dependency `thiserror` | `crates/conduit-webdav/Cargo.toml:11` | 1 |
| **Collapse:** the "call, check 200, return body" helper, written five times | `notifications/rpc.rs:14-21`; `telemetry.rs:28-35`; `apps_camera.rs:15-22`; `media.rs:229-231`; `handoff.rs:20-27` | about 30 saved |
| **Collapse:** client handshake sequence written three times; `HANDSHAKE_MAX_PAYLOAD` defined twice | `manager.rs:30,786-801,1271-1282`; `bridge.rs:57,470-477` | about 25 saved; also fixes F-14 in one place |
| **Collapse:** staged-write loop written four times | `dav.rs:586-614,670-679,681-704`; `transfer.rs:189-220` | about 50 saved; one place for the busy guard (F-13) |
| **Collapse:** serial validation, three copies | `hooks.rs:77-79,170-173`; `clipboard.rs:118-121` | about 8 saved (F-43) |

FFI exports with no Swift caller: `ConduitClient::state` (`lib.rs:516-518`), `usb_presence` (`:555-557`), `transport_mode` (`:615-617`), `active_route` (`:619-621`), `hide_sensitive_apps` (`:645-647`), `list_notifications` (`:679-682`), `vfs_stat` (`files.rs:221-224`), `adb_bridge_local_port` (`adb_bridge.rs:136-138`). The FFI list in HANDOFF 4.1 is also stale: it omits `session_epoch`, `stop_usb_watch`, `set_route_hold`, `usb_presence` and `subscribe_usb_presence`.

### 4.2 macOS

| Item | Location | LOC |
|---|---|---|
| `SessionSecretStore.isPaired`, `currentMetadata`, `currentLastLanHost` | `macos/Conduit/SessionSecretStore.swift:53-71` | 17 |
| `TelemetryStore.batteryLine`, `nowPlayingLine`, `hasMedia` | `macos/Conduit/TelemetryStore.swift:132-140,151-156` | 14 |
| `LanHostInspector.localPrivateIPv4s`, `preferredPrivateInterface`, `preferredPrivateIPv4` | `macos/Conduit/LanDiscoveryController.swift:98-104,119-121` | 9 |
| `VideoToolboxDecoder.stats` and write-only counters | `macos/Conduit/VideoToolboxDecoder.swift:37-38,56-58,84,195,198` | about 8 |
| `PairingController.focusQrPanel`, `isQrPanelVisible`, write-only `lastSasCode` | `macos/Conduit/PairingController.swift:12,17,125-127` | 5 |
| `ScrcpySessionManager.stopAll`, `CameraController.switchLens`, `TunnelModel.reconnectAfterPairing`, `usbStreamingBlocked` | `ScrcpySessionManager.swift:409-411`; `CameraController.swift:168-170`; `TunnelModel.swift:98,221-223` | 10 |
| Unused colour and key constants | `UI/PcMode/PcModeStyle.swift:25-27`; `UI/PixelTheme/PixelPalette.swift:112,217,219,224`; `Helpers/KeyboardShortcuts.swift:104,122-125`; `Helpers/TerminalTheme.swift:73` | 13 |
| Single-line unused properties: `WirelessMediaController.isStreaming`, `WirelessScrcpyController.usbAttached` | `WirelessMediaController.swift:105`; `WirelessScrcpyController.swift:92` | 2 |
| Test-only: `AdbDeviceList.usbDeviceSerials`, `androidUsbSerials`, `hasUsbDevice`. `CLAUDE.md` rule 3 still cites `androidUsbSerials` as a live filter; the app no longer calls it | `macos/Conduit/Helpers/AdbDeviceList.swift:8-41` | about 30 |
| Dead branch made redundant by the unconditional gateway append (F-19) | `macos/Conduit/Helpers/LanEndpointHelpers.swift:134-135` | 3 |
| **Collapse:** package-name grammar, three copies | `Helpers/PhoneTasks.swift:10-15`; `Scrcpy/ScrcpyCommandBuilder.swift:274-282`; `PhoneAppLauncher.swift:21-29` | about 15 saved |
| **Collapse:** spawn-with-timeout loop, four copies | `AdbRunner.swift:43-80`; `PairingController.swift:341-362`; `PcModeController.swift:651-673`; `MountManager.swift:232-251` | about 60 saved; one helper also removes the blocking sleeps (F-60) |
| **Collapse:** refusal-line check and display power-on fallback, four copies each | `PhoneTaskClient.swift:40-42,165-175`; `PhoneAppActions.swift:62`; `FreeformSettingsGuard.swift:99-105,116-124,138-142`; `PhoneQuickActions.swift:107-117` | about 35 saved |
| **Collapse:** eleven near-identical FFI listener bridge classes into one generic | `TunnelModel.swift:44,50,56`; `ClipboardController.swift:51`; `CameraController.swift:102`; `WirelessMediaController.swift:80`; `TelemetryStore.swift:23`; `HandoffController.swift:24`; `ScreenshotHandoffController.swift:34`; `WirelessScrcpyController.swift:76`; `NotificationStore.swift:72` | about 60 saved (estimate) |
| **Collapse:** screenshot Save reimplements `HandoffDestination.unique` with weaker rules | `ScreenshotHandoffController.swift:219-243` | about 20 saved; fixes F-58 |

### 4.3 Android

| Item | Location | LOC |
|---|---|---|
| `CompanionSession`'s own handshake path (`secret`, `helloBody`, `nonce`, `handshake()`, `writePlain`); production always passes `preAuthenticated` with dummy values | `CompanionSession.kt:199-204,450-452`; `CompanionService.kt:520-526` | about 20 |
| Legacy plaintext `session.key` migration on both platforms (pairing replaced it in Slice 7.4); remove once no install predates it | `SecureKeyStore.kt:147-157`; `macos/Conduit/SessionSecretStore.swift:47-51,110-120,315-325` | about 40 |
| `ProtocolCodec.writeFrameParts`, `CompanionService.pushEvent`, `ShareStaging.metas`, `AdbBridgeSession.openStreams`, `DeviceCodec.decodeCall`, `PhoneTheme.TONE_LEVELS`, `PixelMotion.slowSpatial` and `slowEffects` | `ProtocolCodec.kt:89-96`; `CompanionService.kt:942-944`; `ShareStaging.kt:47-48`; `AdbBridgeSession.kt:102`; `DeviceCodec.kt:109-110,271`; `ui/PixelMotion.kt:27-28,36-37` | 21 |
| Write-only `cachedLoaded`; never-passed `onPostAuthSocketReady`; never-called `DerivedPairing.wipeMacs()`; unused `ERR_LOCKED` | `PairingSessionManager.kt:37-38`; `CompanionSession.kt:27,80`; `PairingProtocol.kt:40,224-227` | about 12 |
| **Collapse:** three wire reader/writer implementations | `Wire.kt:10-81`; `NotificationModel.kt:254-328`; `ProtocolCodec.kt:381-397` | about 90 saved |
| **Collapse:** two JPEG shrink loops; two identical bounded-read helpers; two package-name validators | `MediaStoreBridge.kt:135-156`; `ScreenshotObserverBridge.kt:382-412`; `ClipboardBridge.kt:179-189`; `ShellClipboardAgent.kt:256-266`; `AppsCameraCodec.kt:93-104`; `DesktopLaunchRequest.kt:27-38` | about 50 saved |
| **Collapse:** four identical catch bodies (all are `IOException` subclasses) | `CompanionService.kt:495-510` | 12 saved |
| **Split:** `CompanionService` companion object mixes prefs, the bridge store and the session registry | `CompanionService.kt:702-1006` | 0 saved; about 305 lines moved into `CompanionPrefs` and `SessionRegistry` |

### 4.4 Scripts

| Item | Location | LOC |
|---|---|---|
| `PHONE_SERIAL` cache never takes effect (every caller uses a subshell) | `scripts/probes/perf-baseline.sh:71,80,92` | 3 |
| Unreachable `die` after an assignment that already exits under errexit | `scripts/probes/perf-baseline.sh:223,312` | 2 |
| Redundant `rm`, `chmod` and bundle-id guard | `scripts/run-macos.sh:76,79,85` | 3 |
| Always-true test | `scripts/build-scrcpy.sh:78` | 1 |

**Approximate totals:** about 250 lines of directly removable code, about 450 lines saved by the listed merges, and 409 lines of mock code moved out of the shipped Rust library.

---

## 5. Hardening and optimization roadmap

Ordered by leverage. None of these repeats a HANDOFF section 10 task or proposes anything listed as rejected in 10.8.

### 5.1 Before the next release

1. **Transactional pairing** (F-01, F-02, F-10). One shared "credentials changed" path per platform; confirm-before-replace; SAS gate; previous key kept until the first good handshake. Add a test on each side that a cancelled or failed pairing leaves stored credentials byte-identical.
2. **R8 keep rule and a mapping check in CI** (F-03). The shipped build type currently has a broken clipboard agent path.
3. **Release signing and versions** (F-04). Real keystore from a protected secret; tag-derived `versionName` and `versionCode` for both the APK and `Info.plist`.
4. **Pre-auth bounds on the phone** (F-06, F-07). Two small edits remove the local-app denial of service.
5. **WebDAV MOVE/COPY** (F-11, F-12, F-13). Three small edits in `dav.rs`, each with a loopback test.

### 5.2 Structural changes that remove whole classes of bugs

1. **One session-lifetime owner on Android.** F-15, F-16, F-51 and the staged-upload leak share a cause: work started on behalf of a session is not tied to that session's lifetime. Give `CompanionSession` a closed-state check that every start-style RPC consults after returning, and make the RPC worker's catch cover `InterruptedException` and executor rejection in one place.
2. **Generation tokens for every async controller on macOS.** F-24, F-25, F-26, F-56 and F-57 are the same defect: a completion handler acts on state that has since moved on. `PairingController` already uses `qrGeneration`; apply the same pattern to `WirelessMediaController`, `WirelessScrcpyController`, `HandoffController` and `FileBrowserStore.loadDirectory`.
3. **One process runner on macOS.** Four copies of spawn-with-timeout exist, two of them block cooperative-pool threads and one has no timeout. A single runner built on `terminationHandler` and a continuation fixes F-23 and F-60 and removes about 60 lines.
4. **One staged-write helper in Rust** that takes the busy guard itself. Four copies exist and two forgot the guard (F-13).
5. **Trusted-network scoping for Wireless Mode.** F-08, F-09, F-19 and F-20 all follow from "Wireless Mode on" meaning "listen and dial everywhere". Record the network identity at pairing and at each authenticated LAN session; listen, advertise and dial only on recorded networks, with an explicit prompt to add a new one.
6. **Zeroizing secret type end to end** (F-21). One `Zeroizing<Vec<u8>>` alias used by `TransportConfig`, `TransportHandle`, `BridgeConfig` and the FFI records, plus a keyless metadata read in Swift.

### 5.3 Supply chain and build

1. Pin scrcpy to a commit hash and verify or build the server jar (F-30).
2. Pin third-party actions to commit hashes; drop the Rust cache from release builds; add a wrapper checksum (F-31, F-62).
3. Enable the hardened runtime for Release, then notarize and correct the first-launch instructions (F-32, F-62).
4. Bring `pc-mode-probe.sh` up to the serial rule the other probes already follow, and make its restore uninterruptible (F-33, F-34).
5. Correct the "read-only" claim for `perf-baseline.sh` in its header and in `CLAUDE.md`: it sends key events, launches the app and resets `gfxinfo` (F-61).

### 5.4 Performance items not in HANDOFF

| Item | Location | Note |
|---|---|---|
| `media.query` runs a full count cursor for every page on the single RPC worker | `android/.../MediaStoreBridge.kt:80-81` | Count once per (category, search), or only when `offset == 0` |
| `keyStore.load()` (file read plus Keystore decrypt) on every accepted connection | `android/.../CompanionService.kt:467` | Cache per accept-loop generation; also part of F-07 |
| Every scrcpy session polls at 10 Hz because of the rotation patch | `scripts/scrcpy-runtime-rotation.patch:83-84` | Event-driven wake instead; part of F-35 |
| Upload staging lives under `externalCacheDir`, so commit may fall back to a full second copy if the rename across the app-private and shared-storage mounts is refused | `android/.../AndroidVfsBackend.kt:238-261,449` | Unmeasured. Time `write_commit` for a 1 GiB upload on the device; if the copy path is taken, stage beside the destination instead |
| `pm path` verification awaited inline in the device-tracking loop delays unplug detection by up to 5 s when another Android device is attached | `crates/conduit-transport/src/usb_watch.rs:244` | Spawn the verification or select it against the pipe read |
| Four Keychain reads at launch, not the two HANDOFF records | `macos/Conduit/PairingController.swift:47`; `LanDiscoveryController.swift:550`; `AppDelegate.swift:311`; `TunnelModel.swift:118` | Extends Task 7: one read, passed down |

### 5.5 Documentation corrections found along the way

- `CLAUDE.md` rule 3 cites `AdbDeviceList.androidUsbSerials` as a live filter; it is now test-only.
- `CLAUDE.md` says the README's `adb install` line is stale; `README.md:39,98` already use `-s <serial>`.
- `macos/Conduit/SessionSecretStore.swift:5` states an accessibility class that is probably not honoured on the file-based keychain (F-59).
- `android/app/src/main/AndroidManifest.xml` describes DUMP as "only the adb shell (and system)"; it is a development permission that can be granted to apps (F-50).
- HANDOFF 4.1's FFI surface list is missing five exports added with the USB upgrade work.
