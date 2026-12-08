# Audit and optimization sweep: implementation log

Branch `opt/audit-sweep`, started 2026-12-07 from `3f90488`. Sources: `docs/HANDOFF.md` section 10,
`docs/audit/fable-5-2-audit.md` (F-items), `docs/audit/senior-code-review.md` (R-items).

Rules for this sweep: one local commit per verified batch; no `adb`, no GUI launch, no Keychain access, no push.
Every batch passes the four gates before its commit:

1. `cargo test --workspace`
2. `swift test --package-path macos`
3. `(cd macos && xcodegen generate)` + unsigned Debug `xcodebuild`
4. `./gradlew --no-daemon :app:testDebugUnitTest :app:assembleOptimized`, and (Batch 1 on)
   `grep -c ShellContext android/app/build/outputs/mapping/optimized/usage.txt` = 0

A commit cannot record its own hash, so each batch's hash is written in the next batch's entry; the last
batch is `HEAD`. No live-phone verification was possible in this sweep (no `adb`): every behaviour change is
covered by unit tests only, and on-device checks are listed as follow-ups.

Housekeeping: the untracked session export `2026-12-07-055450-local-command-caveat...txt` belongs to the user;
it is ignored through the repository's local `info/exclude`, not committed or deleted.

## Baseline (`3f90488`, before Batch 1)

All four gates passed. Universal release FFI (`scripts/build-rust-ffi.sh`, no `--dev`) for every size below.

| Measure | Value |
|---|---|
| Rust tests (`cargo test --workspace`) | 354 passed, 0 failed |
| Swift tests (`swift test`) | 216 Swift Testing + 77 XCTest |
| Android unit tests (`testDebugUnitTest`) | 319 |
| `app-optimized.apk` | 5,054,640 B |
| `macos/Libs/libconduit_ffi.a` (universal, static) | 195,428,136 B |
| `ShellContext` lines in `usage.txt` | 6 (F-03 commit `315f722` kept the five hooks; synthetic outlines and `this$0` were still removed) |

## Batches

### Batch 1: hotfixes

Gate attempts: 1 (passed first time). Commit: recorded in the Batch 2 entry.

| Item | Change | Tests |
|---|---|---|
| F-03 | `-keep` the whole `ShellContext` and its inner classes; the API 31 `AttributionSource` builder moved to `ShellAttribution` so R8's API outlining no longer synthesizes classes inside `ShellContext`; `minifyOptimizedWithR8`/`minifyReleaseWithR8` now fail if `usage.txt` lists `ShellContext` | build check (`usage.txt` count 6 -> 0) |
| R-04 | `ConnectionEdge` helper; `ClipboardController` marks the pasteboard handled only on a real session start; `FileBrowserStore` loads the storage summary only on a session start | `ConnectionEdgeTests` |
| F-11 | MOVE/COPY onto an existing phone file no longer deletes it first; rename / staged write / copy replace it with `overwrite = true` (directories and metadata-store entries still delete first) | `move_overwrite_never_deletes_the_destination_before_the_rename`, `copy_and_safe_save_overwrite_keep_the_destination_on_failure` |
| F-12 | MOVE/COPY onto an ancestor of the source is 403 | `move_or_copy_onto_an_ancestor_is_403` |
| F-13 | MOVE, COPY and LOCK-create hold the VFS busy guard | `staged_writes_outside_put_hold_the_busy_guard` |
| F-28 | `NotificationFilter.guarded` skips a row whose extras throw (posted and snapshot paths) | `guardedSkipsRowsWhoseExtrasThrow` |
| R-13 | Tracker keyed on the phone's notification `key`; `NotificationSignature` deleted | `identity_is_the_phone_key_so_clone_apps_stay_separate`, `identity_ignores_time_for_the_same_key` |
| R-14 | New flags bit `FLAG_ALERTING = 0x10` (layout and golden bytes unchanged; old peers ignore it), set by the phone unless `FLAG_ONLY_ALERT_ONCE`; an identical alerting re-post with a newer post time toasts; a snapshot row posted after the session stamp toasts once | Rust: `alerting_flag_is_bit4_and_keeps_the_layout`, `identical_alerting_repost_toasts_but_alert_once_does_not`, `snapshot_row_posted_after_session_start_toasts_exactly_once`, `added_absorbed_before_priming_toasts_from_the_snapshot`, `restamped_session_keeps_a_listener_backlog_silent`, `post_racing_the_snapshot_toasts_once`; Kotlin: `alertingFlagIsBit4AndMovesNothingElse`, `alertOnceUpdatesAreNotAlerting` |
| R-15 | OTP: strong vs weak keywords (weak ones must be linked to the digits), 19xx/20xx four-digit runs rejected, digits after "call"/"dial" rejected, "code" may end a longer word (not postcode/barcode/promocode) | extended positive/negative tables in `otp.rs` |

Caveats: the R-14 snapshot boundary compares the phone's post time with the Mac clock, so clock skew moves it.
"Your PIN 4821" and four-digit codes that look like years no longer offer "Copy code". The old companion on the
phone never sets the alerting bit, so the identical re-post fix needs the new APK installed.

| Measure | Value |
|---|---|
| Rust tests | 363 |
| Swift tests | 217 Swift Testing + 77 XCTest |
| Android unit tests | 322 |
| `app-optimized.apk` | 5,054,640 B |
| `libconduit_ffi.a` | 195,508,376 B |
| `ShellContext` in `usage.txt` | 0 |

### Batch 2: pairing and lifecycle

Batch 1 commit: `439b148`. Gate attempts: 1 (passed first time). XCTest totals are the sum of the two XCTest
bundles (`ConduitScrcpyTests` + `ConduitHelpersTests`); earlier drafts counted one bundle only.

| Item | Change | Tests |
|---|---|---|
| F-02 | Last LAN host moved from the Keychain payload to UserDefaults, keyed by the paired peer id; old payloads that still carry a host are migrated once and never written back; save / unpair / migration share one lock; unpair clears the host | `PairingSecretPayloadTests`, `LastLanHostStoreTests` (throwaway defaults suite, no Keychain) |
| F-01 (scoped) | Mac: the QR result is saved only after the generation / cancel check; an existing pairing asks before a new QR is shown; first pairing has no extra click; no SAS "codes match" step. Phone: an existing pairing shows a "Replace the current pairing?" card before contacting the Mac; Keep current leaves the stored key byte-identical | `QrPairingPolicyTests`, `PairingTransactionTest` |
| F-10 | Code pairing runs the full credentials-changed path (`CompanionService.start(..., reloadWireless = true, credentialsChanged = true)`) | `PairingTransactionTest` (order, refused start) |
| R-50 | `AdmissionGate` epoch bumped by unpair, pause, new credentials and service stop; a handshake that started under an older epoch is closed, not installed (control and bridge sessions); unpair wipes the key first and closes USB sessions too | `AdmissionGateTest` |
| R-51 | Process-wide `SecureKeyStore` lock; redundant main-thread key read at service start removed | `saveAndWipeOnSeparateInstancesSerialize` |
| R-70 | A failed or declined QR payload is not resubmitted until a different code, "Try again" or manual entry | `QrSubmitGateTest` |
| R-71 | Camera, notifications, call awareness and the QR camera button route to App info after a permanent denial (only when the permission was asked before) | `QrSubmitGateTest` (routing cases) |
| R-01 | New FFI `ConduitClient.shutdown()` (idempotent: USB watcher, WebDAV, ADB bridge, tunnel) also run from `Drop`; `TunnelModel.resetClient()` calls it and fires `onClientDestroyed`; all 14 stores with `attach` gained `detach()`, registered in pairs in `AppDelegate` | `shutdown_is_idempotent_and_refuses_later_calls` (also subscribes after shutdown without panicking), `ClientAttachmentsTests` |
| F-05 | Bonjour resolver: `cancel()` holds a strong reference, the C callback context is retained and released exactly once, `deinit` frees leftovers | `RetainedCallbackContextTests` |
| F-06 | Paused path reads the hello with the 256-byte handshake cap | `AdmissionGateTest` (oversize, 9 MiB header) |
| F-07 | At most 4 unauthenticated loopback handshakes; the key is decrypted once per admission epoch and the cache is zeroed on rebind, unpair and stop | `AdmissionGateTest` |
| F-14 | ADB bridge handshake bounded by `connect_timeout` | `silent_peer_handshake_times_out` |
| F-15 | `InterruptedException` caught on the RPC worker and in the accessibility dispatch | `SessionLifetimeTest` |
| F-16 | Camera start, mirror start and screenshot watch re-check a closed session and stop the stream | `SessionLifetimeTest` |
| F-23 | Unpair awaits the async `MountManager.unmountForUnpair()`; blocking `unmountAll()` is termination-only; a second Unpair or a QR start during teardown is refused | build only (no pure logic to extract) |
| F-24 | Per-start token in `WirelessMediaController`: a stale failure is ignored; a late success or state push while idle sends a stop | `StreamStartGateTests` |
| F-25 | Bridge teardown holds `busy = .disarming`, stops only its own bridge, then reconciles | `BusyClaimTests` |
| F-26 | Dismissing a toast always hides that toast; `finishReceive` bails out when its toast was replaced | `ToastSlotTests` |
| F-29 | A refused `startForeground` on a sticky restart stops the service (`START_NOT_STICKY`) | `SessionLifetimeTest` (ForegroundStart case) |
| F-33 | `pc-mode-probe.sh` refuses `:5555`, mDNS and non-bridge `host:port` serials, requires a `usb:` + `model:` row and `pm path com.conduit.companion` | `bash -n` only (shell, no harness) |
| F-34 | Probe cleanup ignores a second Ctrl-C, writes start values to `$OUT` before the first change, prints exact recovery commands on a failed read-back, tracks the launcher-check scrcpy pid | `bash -n` only |

Not done by design (scope): F-01 steps 3-4 (hold the key until "codes match", keep the old key until the first
handshake). Not verified on the phone: the new replace card, permission routing and the admission epoch.

| Measure | Value |
|---|---|
| Rust tests | 365 |
| Swift tests | 236 Swift Testing + 77 XCTest |
| Android unit tests | 350 |
| `app-optimized.apk` | 5,058,760 B |
| `libconduit_ffi.a` | 195,561,496 B |
| `ShellContext` in `usage.txt` | 0 |

### Batch 3: Rust performance (HANDOFF Phase 2)

Batch 2 commit: `e7ae30f`. Gate attempts: 1 (passed first time).

| Item | Change | Tests |
|---|---|---|
| Task 8 | In-place AEAD: `seal_frame` encrypts `[header \| payload]` in place; the reader opens in its own buffer; owned decoders (`open_frame_owned`, `RpcRequest`/`RpcResponse`/`Push`, `ReadChunk::decode_owned`, `StreamMessage::from_frame_owned`). Wire bytes unchanged (shared Android vector passes) | `in_place_seal_and_open_match_the_copying_paths`, `in_place_writer_is_byte_identical_to_seal_frame`, `owned_decoders_match_borrowed` |
| Task 9 | Writer task (`lanes.rs`) with control and bulk lanes. Deviation: a small RPC frame takes the control lane only when no bulk frame is queued, because a pipelined upload's short last chunk would otherwise overtake its predecessors (the phone answers 416); in practice ping/pong overtake. Pipelined windows (`conduit-vfs/src/pipeline.rs`, in-task, in offset order): VFS upload 4, VFS download 4, WebDAV PUT 2, GET prefetch 4, share download 2; busy guards held through commit; `.conduit-part` rename kept | `ping_rtt_stays_bounded_while_bulk_frames_are_queued` (ping/total about 0.12 with lanes vs 0.95 without), `concurrent_calls_on_one_session_get_their_own_answers`, `pipelined_transfers_are_byte_identical_and_in_order`, `an_error_mid_pipeline_aborts_cleanly`, `put_and_get_are_pipelined_in_order`, `share_download_pipelines_and_is_byte_identical`, `share_download_rejects_size_mismatch_and_stops_on_errors`, lane and window unit tests |
| Task 10 | `[profile.release] debug = 0, strip = "debuginfo"`; dev dependencies at `opt-level = 2`; `bindgen` feature gates the `uniffi-bindgen` bin (`build-rust-ffi.sh` passes `--features bindgen`); `CachingVfs` capped at 256 directories, LRU. No `panic = "abort"` | `directory_cache_is_capped_with_lru_eviction` |
| R-10 | One `session_feed.rs` runner for the six feeds, keyed on the session number | `session_feed_runner_reports_each_session_once` |
| R-11 | Default 30 s call deadline, `call_within` for explicit limits (10 min for delete, rename, search, storage summary); timed-out calls are dropped and no longer hold the upgrade's quiesce | `a_call_the_phone_never_answers_times_out_and_the_session_survives`, `long_running_methods_get_the_long_deadline` |
| R-12 | `on_runtime` aborts its task when the caller is dropped (panics still map to errors); spawned reads in `transfer.rs` / `dav.rs` removed; partial files removed and staged writes aborted on cancel | `on_runtime_work_is_cancelled_with_its_caller`, `cancelled_transfers_stop_and_clean_up`, `remove_on_drop_cleans_partial_files` |
| R-19 | `subscribe_push()` yields `Arc<Push>` shared by all subscribers | `pushes_are_shared_between_subscribers` |
| R-20 | `VfsBackend::list_all` returns `Arc<[FileEntry]>`; `stat` uses a name index | `listings_are_shared_and_stat_uses_the_name_index` |
| R-21 | PROPFIND takes one lock snapshot, measures the body, writes it in 64 KiB pieces; XML unchanged; dead `LockTable::active_on` removed | `propfind_streams_large_directories` |
| R-22 | uniffi with `default-features = false` (`tokio`, `macro-scaffolding`) in the library; `cargo_metadata`, `clap`, `serde_json`, `semver` no longer linked into the shipped library | build |
| R-24 | `p256` with `default-features = false`, `ecdh` only | build + handshake tests |
| R-26 | Video pump sleeps until a frame, a due keyframe request or cancel | `wait_next_blocks_until_a_frame_or_stop`, `wait_next_reports_due_keyframe_requests` |
| F-21 (partial) | Session secret held in a zeroizing buffer in `TransportConfig`, `TransportHandle`, `BridgeConfig` and from the first line of `ConduitClient::new`; pairing keeps zeroizing credentials until `await_result`. FFI pairing records keep a plain `Vec<u8>` because UniFFI's derive rejects a custom `Drop` (E0509) | `secret_is_a_zeroizing_buffer_and_redacted` |
| F-49 | `pm path` checks run as separate tasks so unplug is reported at once; `start_adb_bridge` checks and installs under one lock after starting (a racing second start drops its bridge and returns the first port) | `a_slow_verification_never_delays_unplug_detection`, `install_or_reuse_keeps_the_first_bridge_for_the_same_phone` |
| memory.rs | `conduit-vfs/src/memory.rs` compiled only for tests or the new `test-util` feature | build |

Not measured: Release throughput, CPU per GB and ping-under-load numbers on the V2437 (no `adb` in this sweep).

| Measure | Value |
|---|---|
| Rust tests | 401 |
| Swift tests | 236 Swift Testing + 77 XCTest |
| Android unit tests | 350 |
| `app-optimized.apk` | 5,058,760 B |
| `libconduit_ffi.a` | 82,531,960 B (-58% from 195,561,496 B: release `debug = 0` + `strip`, uniffi without `cargo-metadata`) |
| `ShellContext` in `usage.txt` | 0 |

### Batch 4: macOS performance and PC Mode (HANDOFF Phase 3)

Batch 3 commit: `8da1759`. Gate attempts: 1 (passed first time). Built in a scratch worktree from `e7ae30f`
(Swift only) while Batch 3 ran, then applied here and gated against the Batch 3 FFI library.

| Item | Change | Tests |
|---|---|---|
| Task 11 + R-44 | Latency, battery and Now Playing in small `ObservableObject`s observed only by the views showing them; status menu rebuilt in `menuNeedsUpdate`; status title set only on a state change; PC Mode tray model subscribes to those values directly instead of `storeDidChange` | `MacPerformanceBatchTests` |
| Task 12 + R-45 | Cached sorted notifications, Apps list and theme search (both searches debounced); app icons decoded off main; continuous animations capped at 30 fps (`TimelineView` 1/30); clipboard poll only while connected; Auto-Sync image encode and hash off main; Workspace `NSHostingController` released on close with last section, Apps search and pending ⌘F kept for reopen (A2) | `MacPerformanceBatchTests` |
| Task 13 + R-05 | `scripts/create-local-signing-cert.sh` (written and syntax-checked, never run; exits 0 if the identity exists); session key read once off main, kept in memory, wiped on unpair; route medium, device model and Local Network state stored on change; bridge streams capped at 8 Mbit/s with ≥50 ms buffer, Mirror only at 1600 px, PC Mode and Camera geometry unchanged, USB flags byte-identical (A3); `.kiro/steering/swift.md` updated to "remove `SDL_MAC_BACKGROUND_APP`" | 7 route-tuning tests in `ScrcpyCommandBuilderTests` |
| R-30 | Task snapshot without `RootTask` lines, without the end marker or truncated fails the poll instead of reading as "no windows" | `MacPerformanceBatchTests` |
| R-31 | A failed phone-settings restore stays on the PC Mode card with "Restore Phone Settings Now" and a 30 s retry | same |
| R-32 | The four window-action chains are one cancellable queue type, cancelled per session | same |
| R-34 | Hotspot guard compares the Mac's Wi-Fi gateway with the phone's addresses, so it also applies over USB | same |
| R-36 | A second `start` throws instead of returning silently; PC Mode stops with a message when no display appears in 15 s | same |
| R-39 (partial) | Shared toast/preview panel shell for three panels; the PC Mode taskbar toast and popover share only the mask | build |
| R-41 | A failed permissions refresh keeps the last answer and shows the error | same |
| R-42 | A replaced app-list load cannot overwrite the new load's state | same |
| R-43 | Files, Home and Settings no longer reload on every tab switch | same |

Behaviour changes: user-picked Mirror presets are capped on the bridge (Sharp 16 -> 8 Mbit/s); the Apps search
ignores accents and needs every typed word to match. Known gap: R-34 cannot detect the hotspot when the phone
reports no addresses and no earlier Wi-Fi address is stored. Not measured live: redraws per idle minute, idle
CPU, RSS after close, Keychain prompts per rebuild, ⌘1-⌘6 / ⌘, / ⌘F landing.

| Measure | Value |
|---|---|
| Rust tests | 401 |
| Swift tests | 273 Swift Testing + 84 XCTest |
| Android unit tests | 350 |
| `app-optimized.apk` | 5,058,760 B |
| `libconduit_ffi.a` | 82,531,960 B |
| `ShellContext` in `usage.txt` | 0 |

### Batch 5: Android performance and APK (HANDOFF Phase 4)

Batch 4 commit: `a4d85e0`. Gate attempts: 1 (passed first time). Built in a scratch worktree from `e7ae30f`
(Android and `scripts/` only), then applied here and gated.

| Item | Change | Tests |
|---|---|---|
| Task 14 + R-59 | `AeadSession`: one `Cipher` per direction re-initialized per nonce, sealing into one array after the header (3 -> 1 allocations per frame, measured on the JVM), separate send and receive locks, `close()` drops the key specs; shared golden vectors unchanged. `NotificationCoalescer` holds `Updated` per key for 250 ms (`Added`/`Removed` immediate, a held alerting flag is kept) | 4 new `AeadSessionTest` cases, `NotificationCoalescerTest` (8) |
| Task 15 | Hidden tabs keep their last status instead of re-reading; `MotionBoost` asks for the high refresh rate only on touch, tab switch or status change (the waiting screen's pulse no longer holds 120 Hz); on API 29 All Files Access is reported as needing Android 11 (same check as the file backend) | `ui/Batch5UiTest` |
| Task 16 + A4 | `isShrinkResources = true` (set explicitly on `optimized`, because `initWith` did not copy it); `arm64-v8a` only for release/optimized; `resourceConfigurations += "en"` (AGP 8.7.3 has no `localeFilters`); `build-android-symbols.py` scans Kotlin for icon references and `--check` fails on an icon missing from the table. fontTools is not installed, so the subset font was not regenerated (the scan finds no missing icon). No release signing (F-04 excluded) | `scripts/tests/test_build_android_symbols.py` (6) |
| R-52 | `StallBoundedLock`: a writer stalled 10 s closes the socket and fails the waiter (both session types) | `Batch5PerfTest` |
| R-53 | `ConsentWait`: a stream whose prompt cannot be shown ends at once; an unanswered prompt ends with `ConsentDenied` after 2 min | `Batch5PerfTest` |
| R-54 | The pre-ring alarm volume is persisted (`conduit_ring` prefs) and restored when the service is created | `RingControllerTest` |
| R-57 | Blocking I/O moved out of locks the main thread takes in `PairingSessionManager`, `AdbBridgeController`, `RingController`, `ScreenshotObserverBridge` | `AdbBridgeControllerTest`, `ScreenshotObserverBridgeTest` |
| R-65 | Media sender and pairing server block instead of polling; frames are dropped in place | `Batch5PerfTest` |
| R-73 | `PressScale` replaces press-state reads during composition in `pixelClickable` | `ui/Batch5UiTest` |
| R-75 (partial) | Change signal plus queued re-read instead of timed re-reads; a 5 s fallback poll (was 1 s) remains for values with no callback, such as local IPs | `Batch5PerfTest` |
| F-55 (count cursor) | `MediaCountCache`: the full count query runs only when nothing cheaper knows the total | `Batch5PerfTest` |

Not verified on the phone: cipher reuse under Conscrypt, refresh-rate switching on OriginOS, the look of
`PressScale`, the write-stall path.

| Measure | Value |
|---|---|
| Rust tests | 401 |
| Swift tests | 273 Swift Testing + 84 XCTest |
| Android unit tests | 390 |
| `app-optimized.apk` | 4,324,663 B (-14.4% from 5,058,760 B) |
| `libconduit_ffi.a` | 82,531,960 B |
| `ShellContext` in `usage.txt` | 0 |

### Batch 6: cross-layer session state (R-02, R-03) and wrap-up

Batch 5 commit: `d06bff5`. Gate attempts: 1 (passed first time). Built in a scratch worktree from `a4d85e0`
(Rust + macOS only), then applied here and gated with a fresh universal FFI build.

| Item | Change | Tests |
|---|---|---|
| R-02 | `SessionSnapshot` (state, route, epoch, peer, problem) in `conduit-transport/src/state.rs`, published by one `watch` sender that replaces the whole value atomically (session start sets route, epoch, `Active` and clears the problem together; the `sys.hello` reply is a later update of the same session; teardown clears route and peer with the next state). FFI: one `subscribe_session` (current snapshot first) replaces `state()`, `active_route()`, `session_epoch()`, `peer_info()`, `connection_problem()`, `subscribe_state`, `subscribe_route` and their listener types (Rust-only `session()` / `connection_problem()` kept for `rtt_probe` and tests). Swift: `TunnelModel.apply(_:)` and typed edges (started, replaced, ended, peerIdentified); `AppDelegate`'s `wasActive`/`lastSessionEpoch`, `readSessionEpoch` and `MountManager`'s 2 s peer poll removed; the app catalog refreshes when the phone model arrives (fixes the nil `deviceModel` race) | `session_snapshot_is_published_atomically`, USB-upgrade epoch assertion, `subscribe_session_delivers_the_current_snapshot_first`, `snapshot_conversion_keeps_every_field`, `SessionEdgeTrackerTests` |
| R-03 | `FfiStream` (AsyncStream, one main-actor consumer per subscription, cancelled with it; `.bufferingNewest(2)` for decoded video pictures) and `FfiSubscription`; `FfiListeners.swift` replaces the listener bridge classes in TunnelModel, Clipboard, Camera, Telemetry, Handoff, Screenshot, Notifications and WirelessScrcpy. `VideoFrameSink` stays as the adapter for the two-callback video listener | `FfiStreamTests` (ordering, finish, newest-buffer drop, cancel) |
| Housekeeping | `__pycache__/` and `*.pyc` ignored; `docs/HANDOFF.md` 4.1 (uniffi features), 10.7a (sweep status) and 12 (step 0: on-device verification) updated | n/a |

Known gap: if the phone's hello never decodes, the app catalog does not refresh on its own (the Apps views
still refresh when opened).

| Measure | Value |
|---|---|
| Rust tests | 404 (plus 5 `rtt_probe` example tests) |
| Swift tests | 284 Swift Testing + 84 XCTest |
| Android unit tests | 390 |
| `app-optimized.apk` | 4,324,663 B |
| `libconduit_ffi.a` | 81,961,936 B |
| `ShellContext` in `usage.txt` | 0 |

## Final summary: before and after

Before = `3f90488` (baseline gate run); after = Batch 6 (`b5e8a8d`), every gate run from a clean
`scripts/build-rust-ffi.sh` universal release build. Batch 6's final numbers are in its part 2 section.

| Measure | Before | After | Change |
|---|---|---|---|
| Rust tests (`cargo test --workspace`) | 354 | 404 | +50 |
| Swift Testing tests | 216 | 284 | +68 |
| XCTest tests (two bundles: ConduitScrcpyTests + ConduitHelpersTests) | 77 | 84 | +7 |
| Android unit tests (`testDebugUnitTest`) | 319 | 390 | +71 |
| Python script tests (`scripts/tests`) | 0 | 6 | +6 |
| `app-optimized.apk` | 5,054,640 B | 4,324,663 B | -729,977 B (-14.4%) |
| `macos/Libs/libconduit_ffi.a` (universal, static) | 195,428,136 B | 81,961,936 B | -113,466,200 B (-58.1%) |
| `ShellContext` lines in R8 `usage.txt` | 6 | 0 | build now fails if non-zero |
| Gate attempts per batch | n/a | 1, 1, 1, 1, 1, 1 | no batch needed a retry |

| Batch | Commit | Scope |
|---|---|---|
| 1 | `439b148` | Hotfixes: F-03, R-04, F-11..F-13, F-28, R-13..R-15 |
| 2 | `e7ae30f` | Pairing and lifecycles: F-01 (scoped), F-02, F-05..F-07, F-10, F-14..F-16, F-23..F-26, F-29, F-33, F-34, R-01, R-50, R-51, R-70, R-71 |
| 3 | `8da1759` | Rust Phase 2: Tasks 8-10, R-10..R-12, R-19..R-22, R-24, R-26, F-21 (partial), F-49, test-only memory VFS |
| 4 | `a4d85e0` | macOS Phase 3: Tasks 11-13, R-05, R-30..R-32, R-34, R-36, R-39 (partial), R-41..R-45 |
| 5 | `d06bff5` | Android Phase 4: Tasks 14-16, R-52..R-54, R-57, R-59, R-65, R-73, R-75 (partial), F-55 count cursor |
| 6 | `b5e8a8d` | R-02, R-03, scoped F-17 (phone side), F-19 (off-subnet), F-27 (notification + Stop), docs |

Partial items and why: F-21 (UniFFI records cannot carry a zeroizing `Drop`), R-39 (two PC Mode panels share
only the mask), R-75 (5 s fallback poll for values with no callback). Excluded by instruction in Wave 1: F-04, the Mac
Save prompt of F-17, the approval prompts of F-19, F-20, the off-by-default switch of F-27, F-32, R-16/R-17,
R-56, R-72/R-74, R-78, R-80. (Wave 2 brought R-16 (lenient tails), R-72 and R-74 into scope; see below.) The in-scope halves of F-17, F-19 and F-27 were missed by Batches 1-6 and are
done in Batch 6 part 2 below. Deviation: Task 9 sends small RPC frames on the control lane only when no bulk
frame is queued (ordering of pipelined chunks).

Still owed (needs the phone, not possible without `adb`): install the new APK, the Release probe
re-measurements against the HANDOFF section 9/10 targets, and the on-device checks listed per batch.

### Batch 6, part 2: missed scoped items and corrections

The in-scope parts of F-17, F-19 and F-27 were not in Batches 1-6 as first committed; they are part of the Batch 6
commit. Gate attempts: 1.

| Item | Change | Tests |
|---|---|---|
| F-17 (phone side only) | `ShareIntakeGuard`: only `content://` URIs, never an authority of Conduit's own providers (read from `PackageManager`, `userId@` prefix stripped); per-file limit, a 16 GiB per-intent running total and a 64 MiB free-space margin enforced while copying (re-checked every 16 MiB), partial file deleted on refusal or copy failure; staging swept every 10 min off main (never a share still being copied); share extras read under `runCatching`. No Mac Save prompt | `ShareIntakeGuardTest` (5), `ShareStagingTest` (+2) |
| F-19 (off-subnet only) | `LanEndpointHelpers.dialableCandidates`: the Mac dials only addresses on a directly connected subnet; stale remembered or reported addresses are dropped, not tried last. Gateway behaviour unchanged; no approval prompt | `dropsCandidatesOutsideEveryConnectedSubnet` |
| F-27 (notification + Stop only) | Ongoing notification shows "Your Mac is using this phone's camera" with a "Stop camera" action (explicit immutable PendingIntent); `WirelessMediaCoordinator.stopCameraFromPhone()` stops only a camera stream and reports the existing `StoppedOnPhone` reason (wire unchanged); notification rebuilt on camera start/stop. No off-by-default switch | `OngoingNotificationModelTest` (4), `WirelessMediaCoordinatorTest` (+2) |
| Log | XCTest totals corrected to the sum of both bundles (77 -> 84) | n/a |
| HANDOFF | FFI surface (4.1) and feed description updated for `subscribe_session` / `session_feed.rs` | n/a |

History rewrite (approved by the user on 2026-12-08): the first Batch 5 commit (`ad47f7c`) accidentally
contained two Python bytecode files whose bytecode embedded the checkout's absolute path, and the scoped items
above first landed as a seventh commit. Batch 5 was rebuilt without the two files (`d06bff5`, otherwise
identical), and Batch 6 (`1ab3a31`) and the follow-up (`0f3b421`) were folded into one Batch 6 commit. Those three
hashes are superseded; nothing had been pushed. All four gates were re-run on the rewritten `HEAD`.

| Measure (Batch 6 final, `HEAD`) | Value |
|---|---|
| Rust tests | 404 |
| Swift tests | 285 Swift Testing + 84 XCTest |
| Android unit tests | 403 |
| `app-optimized.apk` | 4,324,835 B (-14.4% from 5,054,640 B baseline) |
| `libconduit_ffi.a` | 81,961,936 B (-58.1% from 195,428,136 B baseline) |
| `ShellContext` in `usage.txt` | 0 |

## Wave 2 (Batches 7-12)

Wave 2 baseline = `4bda7f8` (Batch 6 plus three Activity/Transfer commits), all four gates green:
Rust 404, Swift Testing 294, XCTest 84 (57 + 27), Android 403, `app-optimized.apk` 4,324,835 B,
`libconduit_ffi.a` 81,961,936 B, `ShellContext` in `usage.txt` 0. Batches were built in detached scratch
worktrees in parallel lanes ({7, 8}, {9, 10}, {11}) and applied here one at a time, each gated before its
commit. Commits land in the order they passed (Batch 9 before 7). Commit hashes are in the Wave 2 summary.

### Batch 9: Android services hardening

Gate attempts: 1. Diff: 65 files, +1635 / -804.

| Item | Change | Tests |
|---|---|---|
| F-08 | Wildcard listener accepts a socket only if it arrived on a Wi-Fi, hotspot or Ethernet interface and the peer is on that interface's subnet; cellular, VPN and USB-tether interfaces refused | `NetworkAddressHelperTest` (+2) |
| F-09 | Unauthenticated slots: at most 2 per source address, 8 overall; a locked-out address is never evicted from the LRU | `LanAccessGuardTest` (rewritten, +2) |
| F-17 (phone side) | Already done in Wave 1 (`ShareIntakeGuard`, used by `ShareSender`) | n/a |
| F-18 | `bridge_user_revoked` latch: turning Wireless scrcpy off on the phone makes Mac enable/arm return 409 on every route until the user re-enables it on the phone | `AdbBridgeControllerTest` (+2) |
| F-27 (scoped) | Already done in Wave 1 (`OngoingAction.StopCamera`) | n/a |
| F-50 | `EXTRA_USER_START` removed; the app clears "turned off" in-process before starting the service | n/a (Intent not JVM-testable) |
| F-51 | Both executor sites use `BackgroundWork.tryExecute` | existing |
| F-52 | Clipboard reads the item's own text, never `coerceToText` | build |
| F-53 | RPC queue has count and byte budgets; the reader never blocks; over budget answers 503 | `Batch9ServiceTest` |
| F-54 | LAN `close()` off the main thread; `DesktopActivity` finishes on Back on the phone's own display | `Batch9ServiceTest` |
| F-55 (rest) | Encoder surface released on a failed start; clipboard image served through `openPipeHelper` (no thread per open). Count cursor was Wave 1 | build |
| R-55, R-60, R-66 | One listener state (adds a "can't open port" notification); one session + route value; one call snapshot | `Batch9ServiceTest`, `OngoingNotificationModelTest`, `TelemetryStateTest` |
| R-58 | Error status by errno type; oversize fields raise `PayloadTooLargeException` | `Batch9ServiceTest` |
| R-61..R-64, R-67 | Camera stop tied to stream id; mDNS registration state machine with retry; bridge dials adbd off the reader thread; share expiry from last use on a monotonic clock; one frame-header parser | `WirelessMediaCoordinatorTest`, `NsdAdvertCoreTest`, `AdbBridgeSessionTest`, `ShareStagingTest` |
| 4.3 cuts | `CompanionSession`'s own handshake path removed (fixtures use `TestAuth.kt`); dead members cut; JPEG, bounded-read and package-name helpers collapsed; catch bodies merged; `CompanionPrefs` and `SessionRegistry` split out of `CompanionService`; private wire Reader/Writer copies collapsed onto `Wire.kt` (layout unchanged, golden vectors pass; not the excluded R-17 rewrite). Legacy `session.key` migration kept (deferred: cannot prove no install predates it) | existing |

| Measure | Value |
|---|---|
| Android unit tests | 425 (+22) |
| `app-optimized.apk` | 4,341,319 B (+16,484) |
| Other gates | Rust 404, Swift 294 + 84, `ShellContext` 0 |

Not verified on the phone: F-08 over the hotspot interface, F-53 under load, the Mac's display of the 409 latch.

### Batch 10: Android Compose polish

Gate attempts: 2. Attempt 1 had one unrelated Rust flake (`adb_launcher_runs_validated_argument_array_and_kills_on_drop`,
a process-liveness check, while another lane was compiling); the test passed 5/5 alone and the full
`cargo test --workspace` passed on the rerun. The other three gates passed on attempt 1 on the same tree.
Diff: 18 files, +625 / -319.

| Item | Change | Tests |
|---|---|---|
| R-72 | Toggle rows and quick tiles expose switch role, value and disabled state; segments are a selectable radio group; nav tabs are selectable | build |
| R-74 | Icon glyphs hidden from accessibility; close, torch, countdown, security code and nav badge labelled; hint snackbar announced | `Batch10UiTest` |
| R-76 | Pairing state is Loading / Paired / Unpaired; no status until known; the status pill opens the scanner only when unpaired | `Batch10UiTest` |
| R-77 | `QrPairViewModel` holds one state value and the pairing work (survives recreation); torch state held once. `lifecycle-viewmodel` 2.8.7 declared (already in the APK via `activity-compose`) | `Batch10UiTest` |
| R-79 | `AccessId` enum with a non-throwing lookup | `Batch10UiTest` |
| R-81..R-84 | Root and segmented `BoxWithConstraints` removed; dead switch parameter and `setResult` removed (R-82's `readPending` already gone); protocol constants interpolated, one `SasCode` composable; Restricted Settings help also shown when Conduit Input is missing | `Batch10UiTest` |

| Measure | Value |
|---|---|
| Android unit tests | 431 (+6) |
| `app-optimized.apk` | 4,324,935 B (-16,384 from Batch 9) |
| Other gates | Rust 404, Swift 294 + 84, `ShellContext` 0 |

Not verified on the phone: TalkBack announcements. No Robolectric/Compose UI test deps, so semantics are checked
through extracted logic only.

### Batch 11: scripts, scrcpy patch and CI hygiene

Gate attempts: 1 (the Gradle gate ran through the newly checksummed wrapper). Diff: 10 files, +466 / -144.
Every hash below was fetched, not written from memory.

| Item | Change | Verification |
|---|---|---|
| F-30 | `build-scrcpy.sh` pins scrcpy to commit `a60891aea193d92e7e5c3942700eca63f9d19a5f` (peeled `v5.0.1` from `git ls-remote`), checked after clone and on reuse; `scrcpy-server` SHA-256 `764eb6f7...c536` (downloaded asset, GitHub's asset digest and the Homebrew jar agree). A Homebrew jar is used only if its hash matches, else the pinned asset is downloaded and verified; mismatch exits 1 and stages nothing | `test_supply_chain.py`; both bad cases run in a temp tree |
| F-31 | Every action in `ci.yml` and `release.yml` pinned to a full commit SHA (tag in a comment); Rust and Gradle caches off in release builds; `rust-toolchain` given `toolchain: stable` | `test_supply_chain.py` (4) |
| F-35 | Rotation patch: upstream `SDL_WaitEvent` loop (no 10 Hz poll); a reader thread turns each signal-pipe byte into one event; both pipe ends `FD_CLOEXEC`; handlers installed before `main()`. All three patches applied in script order at the pinned commit and built with meson/ninja (no warnings in the patched file). Not launched. Two identical signals pending at once still coalesce in the kernel; the Mac sender spaces its steps (Batch 8) | build + static test |
| F-61 | `sizes` no longer aborts with no build products; `run-macos.sh` quits only this checkout's app (no `pkill -f`); a failed or skipped scrcpy build deletes the stale staged helper; `perf-baseline.sh` header no longer claims read-only and filters dumpsys before writing | `test_supply_chain.py` |
| F-62 (scoped) | `distributionSha256Sum` from `services.gradle.org/.../gradle-8.9-bin.zip.sha256` (matches a local hash; the wrapper rejected a wrong sum); release triggers only on `vX.Y.Z[-*]` tags and a gate job refuses a tag not on `origin/main`; README and release notes give macOS 13-14 and 15+ first-launch steps for the unsigned build | `test_supply_chain.py` (2) |
| 4.4 cuts | Never-effective serial cache, redundant `rm`/`chmod`/bundle-id guard, always-true test removed; the two unreachable `die` lines made reachable (missing companion now errors instead of exiting silently) | `bash -n` (bash 3.2 and 5.3) |

| Measure | Value |
|---|---|
| Python script tests (`scripts/tests`) | 18 (+12; now also run by `test-all.sh` and macOS CI) |
| Other gates | Rust 404, Swift 294 + 84, Android 431, APK 4,324,935 B, `ShellContext` 0 |

### Batch 7: Rust hardening and cleanup

Gate attempts: 1 (fresh universal `scripts/build-rust-ffi.sh`). Diff: 70 files, +2483 / -1780.

| Item | Change | Tests |
|---|---|---|
| F-36 | Wi-Fi Only chosen during the upgrade finish reconnects on Wi-Fi, not USB | integration test (fails without fix) |
| F-37 | A USB session that starts with presence already Absent ends at once | test (fails without fix) |
| F-38 | Already done: R-11's closed-caller filter (`!r.is_closed()`) | existing |
| F-39 | A user ping in flight holds the upgrade like a call | unit test |
| F-40 | No inline await while the finish is pending; frames still queued at the drain deadline are delivered | test |
| F-41 | Bridge: write timeout, `try_send` (drops only that stream), `Close` sent on every reset, pause after an accept error | test (Close) |
| F-42 | Companion state check fails closed when the query cannot run | test |
| F-43 | One `valid_usb_serial` replaces three copies; rejects `host:port` and mDNS serials | test |
| F-44 | Only a checked proof counts toward the pairing lockout; attempts cannot overrun the window | test |
| F-45 | `stall.rs`: per-operation WebDAV body stall timeout, 10 s limit before a client authenticates | tests |
| F-46 | Unique hidden partial names opened with `create_new` (no symlink follow), removed on failure | tests |
| F-47 | `MetaStore` capped at 4096 entries; `child_path` rejects bad phone-supplied names in `copy_tree` | tests |
| F-48 | Echo-guard memory expires after 120 s; `HelloInfo` accepts a longer tail | tests |
| F-49 | Already done in Wave 1 | existing |
| R-16 | `finish_lenient` for every message except auth, pairing and stream (strict, with tests on both sides); `ReadChunk::decode_owned` no longer lets a tail leak into `data`; clipboard agent framing stays strict. Kotlin decoders unchanged | tests |
| R-18 | Error kinds kept through VFS, transport hook and clipboard; one new FFI case `ConduitError.StorageFull` handled at three Swift sites | test |
| R-23 | One `conduit_transport::lock` helper replaces every skip-on-poison site | existing |
| R-25 | Pairing window and WebDAV locks also expire on the wall clock (sleep-safe) | tests |
| R-27 | `IfExists` and `Depth` enums replace boolean parameters; 7 unused re-exports dropped | existing |
| R-28 | `dav.rs` split into `dav/` modules (pure moves) | existing |
| R-29 | One `hex_lower`, one `ct_eq` (`subtle`, already in the tree), one package grammar | existing |
| F-22 (probe side) | `rtt_probe` tells the user to choose "Allow", not "Always Allow" | example test |
| 4.1 | Removed `notif_clear`, `MediaQueue::generation`, the `clipboard_autosync` getter, `WatcherError::Eof`, `BridgeError::Refused`/`TooManyStreams`, `supervise`, `CachingVfs::clear`, `MetaStore::forget_under`, two status constants and three helpers; `thiserror` dropped from conduit-webdav. Collapsed the call-and-check helper and the client handshake. `None => tokio::spawn` arms (reachable only in `Drop`) replaced by a non-panicking `spawn_feed`. Memory VFS gating was Wave 1. Kept: `try_pop`, `adb_bridge_serial`, `busy_count` (integration tests use them) and every FFI export (Windows consumer). Staged-write collapse partial: one `StagedWrite` lifecycle, two windowed loops remain (different sources) | existing |

| Measure | Value |
|---|---|
| Rust tests | 421 (+17) plus 6 `rtt_probe` example tests |
| `libconduit_ffi.a` | 80,955,856 B (-1,006,080) |
| Other gates | Swift 294 + 84, Android 431, APK 4,324,935 B, `ShellContext` 0 |

### Batch 8: macOS lifecycles and cleanup

Gate attempts: 1 (fresh universal FFI build; Batch 8 adds the `probe_now` FFI method). Diff: 71 files,
+1276 / -508, plus the R-35 loosening below.

| Item | Change | Tests |
|---|---|---|
| F-19 (scoped) | The Wi-Fi gateway is always a candidate inside `buildCandidates` (hotspot kept); off-subnet addresses still dropped; dead branch and the controller's extra append removed. No approval prompt | `LanEndpointHelpers` test |
| F-22 (Mac side) | Pairing save deletes and re-adds the Keychain item, so an "Always Allow" granted to `/usr/bin/security` does not survive a re-pair; `rtt_probe` warns to choose "Allow" (Batch 7) | none (tests may not touch the Keychain) |
| F-56 | A scrcpy process that exits before registration is settled at once | build |
| F-57 | Per-transfer counter instead of a shared flag; load generation; paging capped at 100k entries | tests |
| F-58 | Screenshot Save uses the sanitiser and `HandoffDestination` planner, forces an image extension, sets quarantine; longer Open denylist | tests |
| F-59 | Honest file-keychain accessibility comment; app-icon cache deleted on unpair | test |
| F-60 | `hostName` lookup off the main actor; no blocking sleeps; app launcher has a timeout | `ProcessRunner` tests |
| F-35 (sender) | Rotation reduced to the fewest quarter turns, steps spaced 150 ms with an awaited sleep (identical pending signals coalesce in the kernel) | test |
| R-06 | Rust `probe_now` (2 s ping deadline that also ends a backoff wait), FFI `probe_now`; on sleep PC Mode stops, on wake the tunnel is probed and discovery refreshed | Rust + Swift tests |
| R-33 | One `PhoneScreenPower` owner and one journal for both the shortcut and PC Mode | build |
| R-35 | PC Mode re-plans when screens change and stops with a message if the virtual display (width, height, dpi) no longer matches. Lead change before commit: the comparison was narrowed from the whole plan to the display geometry, so a Dock or menu-bar change alone does not end the session | `screenChangesEnd...`, `dockChangeAloneKeepsTheSession` |
| R-37 | Dead resize coalescing removed | build |
| R-38 | Focus re-sends the tiler's pending target, not stale polled bounds | test |
| R-40 | Poll loops back off after failure; tray readers ordered; cancelling a poll terminates its child | tests |
| R-46 | `DefaultsKey` registry (no key renamed); recovery journal moved to an atomically written 0600 file with a one-time migration | tests |
| 4.2 | One `ProcessRunner` (terminationHandler + continuation + timeout) replaces the four spawn loops; one refusal-line check and one display power-on fallback; listed dead code cut (re-grepped after the Activity/Transfer commits). Partial: two package-name grammars remain because ConduitScrcpy cannot depend on ConduitHelpers. `AdbDeviceList.androidUsbSerials` kept (test-only now; CLAUDE.md rule 3 corrected in Batch 12) | tests |

| Measure | Value |
|---|---|
| Rust tests | 423 (+2) |
| Swift tests | 319 Swift Testing (+25) + 84 XCTest |
| `libconduit_ffi.a` | 80,988,536 B |
| Other gates | Android 431, APK 4,324,935 B, `ShellContext` 0 |

Not verified on the Mac (no GUI launches in this goal): sleep/wake, PC Mode re-plan, rotation spacing, the
Keychain re-add prompt behaviour.

### Batch 12: docs sync and final verification

Gate attempts: 1. Section 5.5 corrections: `CLAUDE.md` rule 3 (the Swift `androidUsbSerials` mirror is
test-only; `hooks.rs::valid_usb_serial` named), rule 5 path (`webdav/dav/`), test counts, `test-all.sh` runs the
script tests, probes are not read-only, the README `adb install` line already uses `-s`; `AGENTS.md` gate table
mirrored; `docs/HANDOFF.md` FFI list (4.1) gains `is_shut_down`, `stop_usb_watch`, `probe_now`, `set_route_hold`,
`usb_presence`, `subscribe_usb_presence`, section 11 no longer calls `perf-baseline.sh` read-only, 10.7a gains a
Wave 2 status paragraph; `AndroidManifest.xml` DUMP comments no longer claim only the shell can hold DUMP (F-50);
`SessionSecretStore.swift`'s accessibility comment was corrected in Batch 8 (F-59). The Wave 1 "excluded" line
above was annotated, since R-16, R-72 and R-74 were in Wave 2's scope.

## Wave 2 summary

| Batch | Commit | Scope | Diff (files, +/-) | Gate attempts |
|---|---|---|---|---|
| 9 | `9b42038` | Android services: F-08, F-09, F-18, F-50..F-55, R-55, R-58, R-60..R-64, R-66, R-67, 4.3 cuts, `CompanionPrefs`/`SessionRegistry` | 66, +1673 / -804 | 1 |
| 10 | `05d2b0b` | Android Compose: R-72, R-74, R-76, R-77, R-79, R-81..R-84 | 19, +650 / -319 | 2 (unrelated Rust flake) |
| 11 | `09ad320` | Scripts/CI: F-30, F-31, F-35, F-61, F-62 (scoped), 4.4 cuts | 11, +485 / -144 | 1 |
| 7 | `b004d84` | Rust: F-36..F-48, R-16, R-18, R-23, R-25, R-27..R-29, F-22 probe, 4.1 cuts | 71, +2519 / -1780 | 1 |
| 8 | `51f31c7` | macOS: F-19 (scoped), F-22, F-56..F-60, F-35 sender, R-06, R-33, R-35, R-37, R-38, R-40, R-46, 4.2 cuts, `ProcessRunner` | 72, +1325 / -508 | 1 |
| 12 | `5aa42e5` | Docs sync (5.5) and this summary | docs only | 1 |
| 8 follow-up | `HEAD` | R-35 screen identity, F-22 rollback, F-18 message (see below) | 6 files | 1 |

Already done in Wave 1 and only verified in Wave 2: F-17 (phone side), F-27 (scoped), F-38 (covered by R-11),
F-49, F-55 count cursor, memory VFS gating, R-03 listener collapse. Partial: F-35 (identical pending signals still
coalesce in the kernel; the Mac spaces its rotation steps), staged-write collapse (two windowed loops remain),
package-name grammar (two copies, module boundary). Deferred: legacy plaintext `session.key` migration (cannot prove
no install predates it). Kept on purpose: FFI exports with no Swift caller (Windows consumer). Excluded by
instruction: F-04, F-17 Mac Save prompt, F-19 approval prompts, F-20, F-27 off-by-default switch, F-32, R-17, R-56,
R-78, R-80.

Still owed (needs the phone or a running app, neither allowed in this goal): install the new APK; on the V2437,
F-08 over the hotspot interface, F-18 latch display on the Mac, F-53 under load, TalkBack; on the Mac, sleep/wake
(R-06), PC Mode re-plan (R-35), 180-degree rotation spacing (F-35), the Keychain re-add prompt (F-22); the Release
probe re-measurements.

## Final summary: Wave 1 + Wave 2

Before = `3f90488` (Wave 1 baseline); Wave 1 end = `b5e8a8d`; Wave 2 base = `4bda7f8` (Wave 1 plus three
Activity/Transfer commits); after = Batch 12 (`HEAD`). Every gate run used a fresh universal
`scripts/build-rust-ffi.sh` build when Rust changed.

| Measure | Before | Wave 1 end | Wave 2 base | After | Change (total) |
|---|---|---|---|---|---|
| Rust tests (`cargo test --workspace`) | 354 | 404 | 404 | 423 | +69 |
| `rtt_probe` example tests | 4 | 5 | 5 | 6 | +2 |
| Swift Testing tests | 216 | 285 | 294 | 319 | +103 |
| XCTest tests (both bundles) | 77 | 84 | 84 | 84 | +7 |
| Android unit tests (`testDebugUnitTest`) | 319 | 403 | 403 | 431 | +112 |
| Python script tests | 0 | 6 | 6 | 18 | +18 |
| `app-optimized.apk` | 5,054,640 B | 4,324,835 B | 4,324,835 B | 4,324,935 B | -729,705 B (-14.4%) |
| `libconduit_ffi.a` (universal) | 195,428,136 B | 81,961,936 B | 81,961,936 B | 80,988,536 B | -114,439,600 B (-58.6%) |
| `ShellContext` in `usage.txt` | 6 | 0 | 0 | 0 | build fails if non-zero |
| Commits | n/a | 6 | n/a | 13 | one per batch, plus one Batch 8 follow-up |

Wave 2 code diff, `4bda7f8..HEAD` before Batch 12: 222 files, +6643 / -3546.

### Batch 8 follow-up (after the final review)

A review after Batch 12 found that the R-35 check committed in Batch 8 still stopped PC Mode on a Dock change:
the planner sizes the display from `visibleFrame`, so comparing width, height and dpi was not enough, and its test
passed on either branch. Amending a committed batch is not authorised in this goal, so the fix is one labelled
follow-up commit, gated like the others. Gate attempts: 1.

| Item | Change | Tests |
|---|---|---|
| R-35 | The session records its screen (`DesktopScreenIdentity`: display number, frame, backing scale) at start and is kept while that screen is attached unchanged. Visible frame (Dock, menu bar) and mid-session settings edits are ignored | `screenChangesEndTheSessionUnlessItsScreenIsUnchanged`, `dockChangeAloneKeepsTheSession` (asserts unconditionally) |
| F-22 / F-02 | If `SecItemAdd` fails after the F-22 delete, the previous pairing is re-added from the in-memory cache (no Keychain read), so a failed save does not leave the Mac unpaired. Both callers save a new pairing; there are no metadata-only saves on this path | none (tests may not touch the Keychain) |
| F-18 seam | The Mac's 409 message now says Wireless scrcpy is turned off on the phone and must be turned on there | build |
| Checks | CI pins keep each action's previous major version; `dialableCandidates` still called after `buildCandidates` changed; no remaining `EXTRA_USER_START` sender in `crates/`, `scripts/` or `macos/`; `rtt_probe` example tests 6/6 on `HEAD` | n/a |
