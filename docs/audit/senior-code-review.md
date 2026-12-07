# Conduit v2: senior code review (second pass)

- **Date:** 2026-12-06
- **Commit:** `79079a8` on `ui/pixelos-expressive`
- **Reviewer:** Claude Fable 5.2 (read-only static review)
- **Scope:** `crates/`, `macos/Conduit/` (not `Generated/`), `android/`, `scripts/`
- **Companion document:** `docs/audit/fable-5-2-audit.md` (pass 1). Nothing in it or in `docs/HANDOFF.md` is repeated here. Where an item replaces several pass-1 findings at once, the F-numbers are named.

## Method and limits

- Static reading only. Nothing was built, run or tested, and no `adb` command was issued.
- Every item has six fields. "Before" is quoted from the source at the cited lines. **"After" is an uncompiled sketch**: it shows the shape of the replacement and has not been built.
- Items are **confirmed by reading** unless marked **plausible**, which means the claim rests on runtime or platform behaviour that was not exercised.
- Performance and size claims carry a number only where one exists in `docs/perf/baseline-2026-12-05.md` or in a build output. Otherwise they say **unmeasured** and name what would measure it.
- Every replacement was chosen to fit the project rules: macOS 13 deployment target (no `@Observable`), no new heavy dependencies, nothing from HANDOFF 10.8. API availability was checked against the pinned versions where the text says so; two were not confirmed by a build and say so (`AsyncStream.makeStream` back-deployment, and which Gradle locale-filter property the pinned AGP accepts).
- Coverage is stated at the top of each section. The cross-layer seams (section 1) were read directly. Sections 2 to 5 come from four parallel review passes; each section says which items had their primary cited lines re-opened and which did not; secondary citations inside those items were not all opened. One reviewer item was merged into another (sleep handling into R-06) and none was found wrong on re-opening.
- `scripts/` was not reviewed again in this pass; pass 1 covers it and nothing new is reported for it here.
- Item ids are grouped by section (R-01 cross-layer, R-10 Rust, R-30 macOS, R-50 Android services, R-70 Android UI), so the numbering has gaps. Estimated line savings are the review passes' estimates, not counts.
- Impact levels: **High** means data loss, a security-relevant gap, or a user-visible failure on a common path; **Medium** means a failure on a less common path or a clear maintenance cost; **Low** is hygiene.

---

## 1. Cross-layer and FFI seams

Read directly: `macos/Conduit/TunnelModel.swift` (all), the session wiring in `macos/Conduit/AppDelegate.swift:170-300,336-355,434-452`, `crates/conduit-ffi/src/lib.rs:422-755`, the active-session loop in `crates/conduit-transport/src/manager.rs:813-1200`, and `CompanionSession.kt:40-145`.

### R-01 · Loophole · High — Unpair never releases the Rust client

- **Location:** `macos/Conduit/TunnelModel.swift:180-197`; `macos/Conduit/AppDelegate.swift:205-220`; `macos/Conduit/MountManager.swift:44-46`; `macos/Conduit/AppCatalogStore.swift:25-27`; `crates/conduit-ffi/src/lib.rs:739-755`.
- **What the code does today:** `resetClient()` cancels three subscriptions and sets `client = nil` in `TunnelModel`. Thirteen stores were each handed a strong reference in `onClientCreated` and nothing ever takes it back:
  ```swift
  func attach(_ client: ConduitClient) {
      self.client = client
  }
  ```
  The Rust side cleans up only in `Drop` (`usb_watch.stop()`, `rt.shutdown_background()`).
- **Why it's flawed:** after Unpair the `ConduitClient` is still referenced by thirteen stores, so `Drop` never runs. The tokio runtime (two `conduit-net` threads), the `adb track-devices` child process and the notification, telemetry, clipboard and share feed tasks stay alive, and the session secret stays in process memory, until the next pairing replaces every reference or the app quits. Unpair is the one moment the user expects the key to be gone. There is also no symmetric "client destroyed" hook, so any new store that forgets to overwrite its reference extends the leak to the re-pair path too.
- **Use this instead:** one owner. `TunnelModel` holds the only strong reference; stores receive it through a scope object that is invalidated on reset. Add an explicit `shutdown()` on the Rust object so teardown does not depend on reference counting across an FFI boundary.
- **How to migrate (Before → After):**
  ```swift
  // Before (TunnelModel.resetClient)
  client?.disconnect()
  client = nil
  ```
  ```swift
  // After (sketch)
  var onClientDestroyed: (() -> Void)?          // AppDelegate calls detach() on each store
  func resetClient() {
      ...
      client?.shutdown()      // new FFI: stops usb watch, bridge, WebDAV, aborts feeds, zeroizes the secret
      client = nil
      onClientDestroyed?()
  }
  ```
  ```rust
  // conduit-ffi (sketch): move the body of Drop into an idempotent method and call it from Drop too
  pub fn shutdown(&self) { /* usb_watch.stop(); webdav.take(); adb_bridge.take(); handle.disconnect() */ }
  ```
  Steps: (1) add `detach()` to each store that has `attach`; (2) add `onClientDestroyed`; (3) add `shutdown()`; (4) add a Swift test that a `weak` reference to the client is nil after `resetClient()`.

### R-02 · Replacement · High — Session state is published as five separate channels and re-assembled by hand in Swift

- **Location:** `crates/conduit-transport/src/manager.rs:146-166` (handle fields), `:860-864` (publish order), `:1168-1174` (peer info arrives later); `crates/conduit-ffi/src/lib.rs:516-538,560-637`; `macos/Conduit/TunnelModel.swift:128-136,245-287,356-359`; `macos/Conduit/AppDelegate.swift:176-192`; `macos/Conduit/MountManager.swift:28-35,102-107`.
- **What the code does today:** the transport keeps `state`, `route`, `peer`, `last_error` and `epoch` in five `watch` channels. The FFI exposes two of them as subscriptions and the other three as getters. Swift subscribes to state and route separately and polls the rest whenever either fires:
  ```swift
  private func readSessionEpoch() {
      if let epoch = client?.sessionEpoch() { sessionEpoch = epoch }
  }
  ```
  A comment records the consequence: "Route and state callbacks arrive as separate main-actor hops in either order, so the probe runs only once both report a live tunnel."
- **Why it's flawed:** one fact ("there is a session, on this route, with this peer, number N") is delivered in pieces, so every consumer handles the intermediate combinations. Two defects follow directly:
  1. `peer_info` is filled when the `sys.hello` reply arrives, which is after `Active` is published, and nothing notifies Swift when it lands. `AppDelegate.swift:192` reads it at the `Active` edge: `self.appCatalog.refresh(device: self.model.deviceModel)`. When the reply has not arrived yet, `deviceModel` is nil and the icon cache directory becomes the fallback `device` (`AppCatalogStore.swift:88-93`) instead of the phone's own. `MountManager` already works around the same race by polling for up to 2 s (`:102-107`).
  2. The epoch is not observable. It is read only as a side effect of a state or route callback, which is why `AppDelegate` needs the `wasActive`/`lastSessionEpoch` bookkeeping at `:176-181`.
- **Use this instead:** one `watch::Sender<SessionSnapshot>` in the transport, one FFI subscription, one Swift handler. The snapshot is replaced atomically, so there are no intermediate combinations.
- **How to migrate (Before → After):**
  ```rust
  // Before (manager.rs:860-864)
  self.route_tx.send_replace(Some(route));
  self.epoch_tx.send_modify(|e| *e = e.wrapping_add(1));
  self.set_state(ConnectionState::Active);
  self.error_tx.send_replace(None);
  ```
  ```rust
  // After (sketch)
  #[derive(Clone, PartialEq)]
  pub struct SessionSnapshot {
      pub state: ConnectionState,
      pub route: Option<TransportRoute>,
      pub epoch: u64,
      pub peer: Option<HelloInfo>,
      pub problem: Option<TransportError>,
  }
  self.session_tx.send_modify(|s| { s.state = Active; s.route = Some(route); s.epoch += 1; s.problem = None; });
  // and on the hello reply: self.session_tx.send_modify(|s| s.peer = Some(info));
  ```
  ```swift
  // After (sketch): one listener, one apply
  func onSession(snapshot: SessionSnapshot) { continuation.yield(snapshot) }   // see R-03
  private func apply(_ s: SessionSnapshot) {
      let replaced = s.state == .active && s.epoch != session.epoch
      session = s
      if replaced { onSessionStarted?(s) }      // typed edge, see R-04
  }
  ```
  This removes `state()`, `active_route()`, `session_epoch()`, `peer_info()`, `connection_problem()`, `subscribe_state` and `subscribe_route` from the FFI (`state()` and `active_route()` are already in the pass-1 cut list as having no Swift caller), the 2 s poll in `MountManager`, and `readSessionEpoch`.

### R-03 · Replacement · Medium — Three different "hop to main" idioms, one of which the code itself says is unordered

- **Location:** `macos/Conduit/TunnelModel.swift:128-136`; `macos/Conduit/NotificationStore.swift:91-96`; `macos/Conduit/ClipboardController.swift:67-72`; `macos/Conduit/TelemetryStore.swift:32-36`.
- **What the code does today:** FFI callbacks arrive on tokio worker threads. `TunnelModel` forwards them with an unstructured task per event:
  ```swift
  subscription = c.subscribeState(listener: Bridge { [weak self] state in
      Task { @MainActor in self?.apply(state) }
  })
  ```
  The stores use a different idiom and say why:
  ```swift
  // DispatchQueue.main keeps events strictly ordered (a toast before its removal).
  DispatchQueue.main.async {
      MainActor.assumeIsolated { self?.handle(event) }
  }
  ```
- **Why it's flawed:** the connection state, the one stream where order matters most, uses the idiom the rest of the codebase avoids for ordering reasons. Whether two `Task { @MainActor in }` created back to back always run in creation order is not something the language documents as a guarantee (plausible, not reproduced). A reordered `reconnecting`/`active` pair leaves the UI on the wrong state until the next event. The second idiom works but allocates a block per event and repeats the same eleven-line bridge class in eleven files (pass-1 cut list).
- **Use this instead:** `AsyncStream` with a single consumer task on the main actor. `yield` is thread-safe and preserves order; the consumer is cancelled with the subscription. `AsyncStream` itself is available on macOS 13. `makeStream` arrived with Swift 5.9 and is expected to back-deploy; if the build disagrees, the `AsyncStream { continuation in ... }` initializer gives the same result.
- **How to migrate (Before → After):**
  ```swift
  // After (sketch): one generic replaces the eleven Bridge classes
  final class FfiStream<Event: Sendable>: @unchecked Sendable {
      let events: AsyncStream<Event>
      private let continuation: AsyncStream<Event>.Continuation
      init() { (events, continuation) = AsyncStream.makeStream(bufferingPolicy: .unbounded) }
      func yield(_ e: Event) { continuation.yield(e) }
      func finish() { continuation.finish() }
  }
  // in TunnelModel.connect()
  let stream = FfiStream<SessionSnapshot>()
  subscription = c.subscribeSession(listener: SessionBridge(stream.yield))
  consumer = Task { [weak self] in                       // inherits @MainActor
      for await snapshot in stream.events { self?.apply(snapshot) }
  }
  ```
  For the video-frame listener, use `.bufferingNewest(n)` so a stalled main thread drops frames instead of queueing them.

### R-04 · Loophole · High — `model.onChange` is one untyped callback, and two of its eight handlers mistake it for a connection edge

- **Location:** `macos/Conduit/AppDelegate.swift:170-198`; `macos/Conduit/PhoneFlashlightController.swift:29-31`; `macos/Conduit/ClipboardController.swift:17,75-81,127-129`; `macos/Conduit/FileBrowserStore.swift:106-121,316-328`; `macos/Conduit/TunnelModel.swift:364-374`.
- **What the code does today:** every change in `TunnelModel` (state, route, USB presence, error text, and the latency figure that is re-measured every 15 s) fires `onChange`, and `AppDelegate` answers by calling `connectionChanged(active:)` on eight stores. Five guard on the edge (`guard active != connected else { return }`), one (`LanDiscoveryController`) is idempotent by checking its task, and two are not guarded:
  ```swift
  // ClipboardController
  func connectionChanged(active: Bool) {
      connected = active
      if active {
          // Whatever is on the pasteboard right now predates this session: never auto-send it.
          handledChangeCount = pasteboard.changeCount
      }
  }
  ```
  ```swift
  // FileBrowserStore
  if active {
      ...
      loadStorageSummary()
  ```
- **Why it's flawed:**
  - **Clipboard Auto-Sync silently drops copies.** The pasteboard is polled every 0.75 s. Any `onChange` that lands between a Mac copy and the next poll marks that copy as already handled, so it is never sent. The latency probe alone produces an `onChange` whenever the measured milliseconds differ, about every 15 s on Wi-Fi. That is a window of up to 0.75 s in every 15 s, so roughly 2 to 5 percent of copies on a jittery link (derived from the two intervals, not measured), with no error shown.
  - **A phone RPC on every UI-only change.** `loadStorageSummary()` sends `vfs` storage RPCs each time the latency figure changes, for as long as the Mac is connected. Unmeasured; `perf-baseline.sh android` idle-wakeup counts with and without the call would show it.
  - The pattern guarantees the next store added will make the same mistake.
- **Use this instead:** typed transitions from `TunnelModel` in place of "something changed": `onSessionStarted(SessionSnapshot)`, `onSessionEnded()`, and a separate `onDisplayChanged()` for badge-only updates. Stores subscribe to the event they mean.
- **How to migrate (Before → After):**
  ```swift
  // Before (AppDelegate)
  model.onChange = { [weak self] in
      ...
      self.clipboard.connectionChanged(active: active)
      self.fileBrowser.connectionChanged(active: active)
      ...
  }
  ```
  ```swift
  // After (sketch)
  model.onSessionStarted = { [weak self] s in
      self?.sessionScoped.forEach { $0.sessionStarted(s) }   // protocol SessionScoped { sessionStarted; sessionEnded }
  }
  model.onSessionEnded = { [weak self] in self?.sessionScoped.forEach { $0.sessionEnded() } }
  model.onDisplayChanged = { [weak self] in self?.storeDidChange() }      // ping ms, error text
  ```
  The immediate one-line fix for the clipboard bug is `guard active != connected else { return }` at the top of `ClipboardController.connectionChanged`. The structural fix also removes `wasActive`, `lastSessionEpoch` and `sessionReplaced()` from `AppDelegate`, and gives pass-1 section 5.2 item 2 (generation tokens) a single source for the token: the session epoch.

### R-05 · Optimization · Medium — Computed properties do system calls and FFI round trips on every render

- **Location:** `macos/Conduit/TunnelModel.swift:62-67,77-79,101-111,319-323`; `macos/Conduit/LanDiscoveryController.swift:21-30,94-96`; callers `macos/Conduit/AppDelegate.swift:443-472`, `macos/Conduit/UI/HomeView.swift:112,155,165,175,186`, `macos/Conduit/PcModeTrayController.swift:132,239,251`.
- **What the code does today:**
  ```swift
  var deviceModel: String? { client?.peerInfo()?.deviceModel }
  var routeMedium: LanEndpointHelpers.RouteMedium {
      LanEndpointHelpers.routeMedium(interface: routeInterface, wifiInterfaceNames: LanHostInspector.wifiInterfaceNames())
  }
  ```
  `wifiInterfaceNames()` calls `SCNetworkInterfaceCopyAll()`. `localNetworkBlocked` calls `getifaddrs` once per saved endpoint. `peerInfo()` crosses the FFI and copies two strings.
- **Why it's flawed:** these are read from `AppDelegate.refresh()`, which runs on every `storeDidChange`, and from several places in one `HomeView` body. On Wi-Fi, one store change performs at least one `SCNetworkInterfaceCopyAll()` call and one FFI call on the main thread, and each `HomeView` render adds more. HANDOFF Task 7 already plans to store `routeMedium` in `applyRoute`; it does not cover `deviceModel`/`peerDescription` (FFI) or `localNetworkBlocked` (`getifaddrs`), which are the additions here. The values change only when the route or peer changes. Unmeasured: wrap `refresh()` in an `os_signpost` interval and read it in Instruments.
- **Use this instead:** stored properties assigned where the inputs change (`apply`, `applyRoute`), and a cached Wi-Fi interface set invalidated by the `NWPathMonitor` that `LanDiscoveryController.swift:573` already runs.
- **How to migrate (Before → After):**
  ```swift
  // After (sketch)
  private(set) var deviceModel: String?            // set in apply(snapshot) from snapshot.peer
  private(set) var routeMedium: LanEndpointHelpers.RouteMedium = .wifi
  private func applyRoute(_ r: ActiveRoute) {
      ...
      routeMedium = LanEndpointHelpers.routeMedium(interface: routeInterface,
                                                   wifiInterfaceNames: LanHostInspector.cachedWifiNames)
  }
  ```
  With R-02 in place, `deviceModel` comes from the snapshot and the `peerInfo()` getter goes away.

### R-06 · Loophole · Low — No sleep or wake handling on the Mac (plausible)

- **Location:** no match for `willSleepNotification` or `didWakeNotification` anywhere under `macos/Conduit/`; heartbeat at `crates/conduit-transport/src/manager.rs:875-878,1030-1041`; defaults at `crates/conduit-transport/src/config.rs:90-91`.
- **What the code does today:** the only liveness check is the transport's own timer: `ping_interval` 5 s, `ping_timeout` 10 s, driven by `tokio::time::interval_at` and `std::time::Instant`.
  ```rust
  if last_rx.elapsed() >= cfg.ping_timeout {
      Err(CycleEnd::Failed(TransportError::Timeout))
  ```
- **Why it's flawed:** PC Mode is hit hardest: scrcpy dies during sleep, the settings restore then runs while the phone is unreachable, and its failure is discarded (R-31), so the phone can keep its display off and its settings changed for the whole sleep. For the tunnel, the phone drops a silent session after its own read timeout, so after any sleep longer than that the Mac wakes holding a dead socket. If the monotonic clock does not advance during sleep (the usual behaviour on macOS, not verified here), nothing fires at wake: the UI shows "Connected", the Finder volume stays mounted on a dead tunnel, and the first sign is the next ping up to 5 s later, or 10 s if the write succeeds into a half-open socket. Plausible; needs a lid-close test.
- **Use this instead:** an explicit wake signal. Observe `NSWorkspace.didWakeNotification` and ask the transport to probe now with a short deadline.
- **How to migrate (Before → After):**
  ```swift
  // After (sketch, AppDelegate)
  NSWorkspace.shared.notificationCenter.addObserver(forName: NSWorkspace.didWakeNotification,
                                                    object: nil, queue: .main) { [weak self] _ in
      MainActor.assumeIsolated { self?.model.probeNow() }
  }
  ```
  ```rust
  // After (sketch): Command::Probe sends a ping and sets a one-shot 2 s deadline in the select loop
  Some(Command::Probe) => { probe_deadline = Some(Instant::now() + Duration::from_secs(2)); /* send ping */ }
  ```

---

## 2. Rust core

Paths are under `crates/`. The review pass read everything except `conduit-transport/src/manager.rs` and `conduit-ffi/src/lib.rs` (covered in section 1) and did not read in full: `conduit-protocol/src/{aead,auth,media,stream,share,device}.rs`, `conduit-webdav/src/{http,junk}.rs`, `rtt_probe.rs`, and tests. The cited lines of R-10 to R-23 were re-opened; R-24 to R-29 were not all re-opened. Nothing was compiled: where a replacement depends on a feature flag, it says so.

### R-10 · Replacement · High — Six feeds each re-implement "wait for Active, re-arm, handle pushes", with three different session-edge detectors

- **Location:** `conduit-transport/src/notifications/feed.rs:102-165`; `handoff.rs:44-84,144-176`; `apps_camera.rs:79-115`; `telemetry.rs:146-195`; `conduit-ffi/src/media.rs:331-374`.
- **What the code does today:** each feed writes its own loop over `handle.subscribe_state()` and `handle.subscribe_push()` inside `tokio::select!`. Handling of a lagged push receiver differs per copy:
  ```rust
  Err(RecvError::Lagged(_)) => feed.restart().await,      // notifications
  Err(RecvError::Lagged(_)) => {}                         // handoff (x2), apps_camera, ffi media, ffi device
  ```
- **Why it's flawed:** "a new session started" is detected three ways: notifications and telemetry treat every wake that lands on Active as new; screenshot and share keep a `was_active` flag and ignore the epoch; orientation and wireless media compare the epoch. The screenshot feed still re-arms after a Wi-Fi to USB swap only because the manager calls `send_replace(Active)` while already Active and `watch` notifies on an unchanged value. That is an implicit contract nothing documents or tests. Five of seven copies silently drop a lag. About 150 lines are duplicated, and `subscribe_session_epoch()` exists with no caller.
- **Use this instead:** one crate-private trait and one runner that owns the state, epoch and push receivers. Return-position `impl Future` in traits is stable on the pinned toolchain. No new dependency.
- **How to migrate (Before → After):**
  ```rust
  // After (sketch)
  pub(crate) trait SessionFeed: Send {
      fn up(&mut self, h: &TransportHandle, epoch: u64) -> impl Future<Output = ()> + Send;
      fn down(&mut self);                                   // left Active, or the session was replaced
      fn push(&mut self, h: &TransportHandle, p: &Push) -> impl Future<Output = ()> + Send;
      fn lagged(&mut self, h: &TransportHandle) -> impl Future<Output = ()> + Send;   // no default: each feed must decide
  }
  pub(crate) async fn run_session_feed<S: SessionFeed>(handle: TransportHandle, feed: S);
  ```
  `ScreenshotFeed::run(handle, sink)` becomes `run_session_feed(handle, Screenshot { sink })`. With R-02 the runner reads one `SessionSnapshot` receiver instead of two.

### R-11 · Loophole · High — RPCs have no deadline, and feeds await them inline (trigger plausible)

- **Location:** `conduit-transport/src/manager.rs:417-423`; `notifications/feed.rs:64,111,124,133,148`; `telemetry.rs:200,205,231`; `handoff.rs:52,65`; `config.rs:90-105`.
- **What the code does today:**
  ```rust
  pub async fn call(&self, method: &str, body: Vec<u8>) -> Result<RpcResponse, TransportError> {
      ...
      rx.await.map_err(|_| TransportError::Aborted)?
  }
  ```
  The feeds call it inside a `select!` arm: `feed.resync().await;`. The config has no RPC timeout field.
- **Why it's flawed:** the phone has one RPC worker thread. If it is stuck on one request while the reader thread still answers PING, the session stays "connected" and every later call waits forever. A feed parked inside its arm sees no state change and drains no pushes, the 256-slot broadcast overflows, and the restart awaits again: toasts stop until the session dies. `TransportError::Timeout` is never produced for a call on a live session. The same wait holds Swift tasks (pass-1 F-60's launcher-with-no-timeout is one visible case).
- **Use this instead:** a per-call deadline in the transport, chosen by the caller, using `tokio::time::timeout` (the `time` feature is already enabled).
- **How to migrate (Before → After):**
  ```rust
  // After (sketch)
  pub async fn call(&self, method: &str, body: Vec<u8>) -> Result<RpcResponse, TransportError> {
      self.call_within(self.rpc_timeout, method, body).await        // config.rpc_timeout, e.g. 15 s
  }
  pub async fn call_within(&self, limit: Duration, ...) -> Result<RpcResponse, TransportError> {
      ...
      tokio::time::timeout(limit, rx).await.map_err(|_| TransportError::Timeout)?.map_err(|_| TransportError::Aborted)?
  }
  ```
  Long transfers already move in bounded chunks, so one default covers them; the manager must also drop the timed-out id from `pending` (send a small `Command::Forget(id)`).

### R-12 · Loophole · Medium — Spawned work detaches when its caller is cancelled

- **Location:** `conduit-ffi/src/files.rs:188` (14 call sites of `on_runtime`); `conduit-vfs/src/transfer.rs:131`; `conduit-webdav/src/dav.rs:469`; the existing guard at `conduit-transport/src/manager.rs:426-431`.
- **What the code does today:**
  ```rust
  Some(rt) => rt.spawn(fut).await.map_err(|_| ConduitError::Transport { message: "task failed".into() })?,
  ```
  ```rust
  inflight.push_back((offset, tokio::spawn(async move { b.read(&p, offset, MAX_CHUNK as u32).await })));
  ```
- **Why it's flawed:** dropping a `JoinHandle` does not abort the task. A cancelled upload or download keeps running to the last byte, holding its busy guard (which blocks the USB upgrade) and appending to the transfer history. A failed download leaves up to three reads running. (That Swift task cancellation drops the Rust future is how UniFFI async is expected to behave; not exercised here.)
- **Use this instead:** the abort-on-drop guard `manager.rs` already defines privately, made generic and `pub(crate)`. No new dependency.
- **How to migrate (Before → After):**
  ```rust
  // After (sketch)
  pub(crate) struct AbortOnDrop<T>(pub JoinHandle<T>);
  impl<T> Drop for AbortOnDrop<T> { fn drop(&mut self) { self.0.abort(); } }
  let mut task = AbortOnDrop(rt.spawn(fut));
  (&mut task.0).await
  ```
  This also closes the staged-upload leak in pass-1 F-46 when paired with an abort call in the transfer's drop path.

### R-13 · Loophole · Medium — Notification identity ignores the Android user (clone-app collision plausible)

- **Location:** `conduit-transport/src/notifications/tracker.rs:28-45,204-208`.
- **What the code does today:**
  ```rust
  pub fn of(record: &NotificationRecord) -> Self {
      Self::new(record.package.clone(), record.id, record.tag.clone())
  }
  ```
  The phone itself de-duplicates on the system notification key, which includes the user id.
- **Why it's flawed:** a cloned app (the vivo App Clone user) or a work profile posts the same package, id and tag as the original. The second `Added` is treated as a repeat and stays silent; `Removed` for one deletes the shared entry; the survivor's next update is then silent as well. Two toasts are missed.
- **Use this instead:** key the tracker on `record.key`, which is already on the wire in both the record and the removal reference. This deletes `NotificationSignature` (about 30 lines).
- **How to migrate (Before → After):**
  ```rust
  // Before
  self.seen.touch(NotificationSignature::of(r), fp)
  // After (sketch)
  self.seen.touch(r.key.as_str().into(), fp)        // Lru<Box<str>, Entry>
  ```

### R-14 · Loophole · Medium — An identical re-post never toasts, and a snapshot that races an add swallows it (frequency plausible)

- **Location:** `conduit-transport/src/notifications/tracker.rs:79-84,236-241`; `feed.rs:63-70`.
- **What the code does today:** the fingerprint hashes only title and text:
  ```rust
  r.title.hash(&mut h);
  r.text.hash(&mut h);
  ```
  and an unchanged fingerprint is `Decision::Silent`.
- **Why it's flawed:** a chat that receives the same short message twice from one sender re-posts the same key with the same title and text, so the second message never toasts. A notification posted between session start and the phone building its list appears in the snapshot (never toasts) and its queued `Added` then matches (silent): it is lost. HANDOFF 7.1 tracks other notification gaps, not these.
- **Use this instead:** a spare flag bit. The record's flags byte is documented as ignoring unknown bits, so an "alerting" bit set by the phone when a post is not alert-once is safe for old peers. For the race, toast snapshot rows posted after the session started.
- **How to migrate (Before → After):**
  ```rust
  // Before
  Some(_) => Decision::Silent,
  // After (sketch): Entry gains post_time_ms
  Some(p) if r.is_alerting && r.post_time_ms > p.post_time_ms => Decision::Toast,
  Some(_) => Decision::Silent,
  ```

### R-15 · Loophole · Medium — OTP extraction returns postcodes, years and phone numbers

- **Location:** `conduit-transport/src/notifications/otp.rs:8-30,108-124,136-164`.
- **What the code does today:** any free-standing 4 to 8 digit run within 120 characters of a keyword wins, and the keyword list includes `"pin"`, `"security"`, `"login"`, `"password"`, `"token"`.
- **Why it's flawed:** the review pass traced these synthetic strings by hand through the matcher (the keyword list was re-opened; the traces were not repeated or run): "Parcel arrives at PIN 560034 today" yields `560034`; "Security update 2026 is ready" yields `2026`; "New login. Call 1800 4190 if not you" yields `18004190`. The Mac then offers "Copy code" for a postcode or a year. In the other direction, a compound word such as "Bestätigungscode" does not match, so real codes are missed.
- **Use this instead:** split keywords into strong (`otp`, `code`, `passcode`, `verification`, `2fa`, `验证码`) and weak (`pin`, `security`, `login`, `password`, `token`, `sign in`). Weak ones must be adjacent to the digits. Reject four-digit runs that look like years and grouped runs after "call" or "dial". Let `code` end a longer word.
- **How to migrate (Before → After):**
  ```rust
  // Before
  if dist > MAX_DISTANCE { continue; }
  // After (sketch)
  let limit = if kw.strong { MAX_DISTANCE } else { 12 };
  if dist > limit || looks_like_year(&cand) || after_call_word(chars, cand.start) { continue; }
  ```
  Add the synthetic strings above to the test table.

### R-16 · Loophole · Medium — Almost no message can gain a field, and a mismatch fails silently

- **Location:** at least 66 `r.finish()?` sites in `conduit-protocol/src/` (`vfs.rs` 17, `device.rs` 11, `media.rs` 8, `apps_camera.rs` 7, `notif.rs` 5, `share.rs` 5, and others); consumers at `conduit-transport/src/notifications/feed.rs:141`, `telemetry.rs:177`, `handoff.rs:74,167`.
- **What the code does today:** every decoder ends with a strict tail check, and consumers discard a decode failure: `let Ok(Some(ev)) = NotificationPushEvent::from_push(&p) else { continue };`.
- **Why it's flawed:** pass 1 flagged this for `HelloInfo` only (F-48). It applies to nearly every message: a newer phone that appends one byte to a notification push makes an older Mac drop every notification with no error and no version hint. The two apps are released separately and the APK cannot update in place today (F-04), so version skew is the normal case. List elements have no length prefix (`FileEntry`, `NotificationRecord`, `AppEntry`), so they cannot be extended even if the outer check is relaxed.
- **Use this instead:** a codec rule: top-level decoders ignore trailing bytes; every new list element type carries a `u16` length prefix; existing elements change only behind a capability bit, because the shared golden vectors pin today's bytes. Keep the strict check for `auth.rs`, `pairing.rs` and `stream.rs`.
- **How to migrate (Before → After):**
  ```rust
  // Before
  r.finish()?;
  // After (sketch)
  r.finish_lenient();          // ignores a tail; decode(encode(x)) == x still holds
  ```
  One test per message: `decode(encode(x) ++ [0xAA]) == x`. Mirror the rule in the Kotlin readers.

### R-17 · Simplification · Medium — Codec boilerplate: reads go through `Reader`, writes are raw byte pushes

- **Location:** `conduit-protocol/src/wire.rs:5-148` and every message module; duplicate constants at `device.rs:67` vs `vfs.rs:53` and `notif.rs:44` vs `apps_camera.rs:41`.
- **What the code does today:** reads use `r.u64()?`; writes use `out.extend_from_slice(&self.size.to_le_bytes()); out.push(u8::from(self.is_dir));`. Every type hand-writes the pair.
- **Why it's flawed:** field order and limits are stated twice per type, in two different styles. The review pass counted roughly 300 read and write call sites and about 60 identical wrapper pairs. The same constant name already has two values: `MAX_MIME_LEN` is 64 in one module and 255 in another.
- **Use this instead:** an in-repo `Writer` mirroring `Reader`, plus a small trait. Not serde, bincode or prost: none of them emits this layout (u16-prefixed strings, u32-prefixed bytes, strict bool), which the Kotlin side shares, and bincode and prost are not in `Cargo.lock`.
- **How to migrate (Before → After):**
  ```rust
  // After (sketch)
  pub(crate) trait Wire: Sized {
      fn put(&self, w: &mut Writer) -> Result<(), ProtocolError>;
      fn get(r: &mut Reader<'_>) -> Result<Self, ProtocolError>;
      fn encode(&self) -> Result<Vec<u8>, ProtocolError> { let mut w = Writer::new(); self.put(&mut w)?; Ok(w.into_vec()) }
      fn decode(b: &[u8]) -> Result<Self, ProtocolError> { let mut r = Reader::new(b); let v = Self::get(&mut r)?; r.finish_lenient(); Ok(v) }
  }
  ```
  Move one module per commit; the `.hex` vectors prove the bytes are unchanged. The Kotlin counterpart is the single `Wire.kt` reader and writer already proposed in the pass-1 cut list.

### R-18 · Simplification · Medium — Error kinds are flattened to strings at three layers

- **Location:** `conduit-vfs/src/error.rs:33-36,60-79`; `conduit-transport/src/clipboard.rs:63-71`; `conduit-ffi/src/share.rs:131,146,148`.
- **What the code does today:**
  ```rust
  #[error("protocol error: {0}")]
  Protocol(String),
  #[error("local i/o error: {0}")]
  ```
  with conversions such as `other => Self::Protocol(other.to_string())` and `Self::Io(e.kind().to_string())`.
- **Why it's flawed:** the transport keeps typed errors, the VFS turns them into text. "Phone paused", "phone off" and an adb hook failure all become `Protocol(String)`, which WebDAV maps to 502, so Finder shows a generic failure. Swift cannot tell disk-full from permission-denied except by matching English text.
- **Use this instead:** carry the kinds; `thiserror` is already a dependency.
- **How to migrate (Before → After):**
  ```rust
  // After (sketch)
  #[error(transparent)] Protocol(#[from] ProtocolError),
  #[error("local i/o error: {0:?}")] Io(std::io::ErrorKind),
  #[error(transparent)] Transport(TransportError),
  // status_of: Transport(PhonePaused | PhoneOff) => 503; Io(StorageFull) => 507
  ```
  Together with R-58 this gives one typed error path from the phone's errno to the Mac's message.

### R-19 · Optimization · Medium — Every push is deep-cloned once per subscriber

- **Location:** `conduit-protocol/src/rpc.rs:86-90`; `conduit-transport/src/manager.rs:204,1181`; seven receivers across the feeds.
- **What the code does today:** `pub struct Push { pub topic: String, pub body: Vec<u8> }` is sent by value through `broadcast::channel(256)`, and a broadcast receiver clones the value on `recv`.
- **Why it's flawed:** seven receivers means seven `String` and seven `Vec<u8>` copies per push, six discarded after a topic compare. A screenshot push carries up to 64 KiB, so up to 448 KiB is copied. Unmeasured (Instruments Allocations on a notification burst).
- **Use this instead:** `broadcast::Sender<Arc<Push>>`. No dependency.
- **How to migrate (Before → After):**
  ```rust
  // Before
  let _ = self.push_tx.send(push);
  // After
  let _ = self.push_tx.send(Arc::new(push));     // from_push(&p) call sites compile unchanged through deref
  ```

### R-20 · Optimization · Medium — `CachingVfs` clones whole listings and scans linearly for `stat`

- **Location:** `conduit-vfs/src/cache.rs:94,99,105-108`.
- **What the code does today:**
  ```rust
  Box::pin(async move { Ok(self.cached_listing(&normalize(path)?).await?.as_ref().clone()) })
  ...
  return dir.iter().find(|e| e.name == name).cloned().ok_or(VfsError::NotFound);
  ```
- **Why it's flawed:** a cache hit on a 5,000-entry directory still clones 5,000 entries (three strings each) per PROPFIND, and Finder's per-file `stat` requests each scan the whole listing, which is quadratic per sweep. Unmeasured. HANDOFF tracks the cache's missing size cap, not this.
- **Use this instead:** return the shared `Arc<[FileEntry]>`; sort once at insert and binary-search.
- **How to migrate (Before → After):**
  ```rust
  // After (sketch)
  fn list_all<'a>(&'a self, path: &'a str) -> VfsFuture<'a, Arc<[FileEntry]>>;
  // Cached { at, entries: Arc<[FileEntry]> } sorted by name; stat: binary_search_by(|e| e.name.as_str().cmp(name))
  ```

### R-21 · Optimization · Medium — PROPFIND builds the whole response in one `String`, bounded only by 100,000 entries

- **Location:** `conduit-webdav/src/dav.rs:318-378,406-425`; `conduit-webdav/src/locks.rs:68-73,131-133`; `conduit-vfs/src/backend.rs:12`.
- **What the code does today:** one `prop_response(...)` per child is appended to a single string; each builds about ten `format!` strings; `active_on` takes the lock-table mutex once per child.
- **Why it's flawed:** the only bound is `MAX_DIR_ENTRIES = 100_000`. At an estimated 700 to 900 bytes per entry that is 70 to 90 MB in one allocation, plus the cloned child list (R-20), plus one lock-table sweep per child.
- **Use this instead:** `std::fmt::Write` into one pre-sized buffer, one lock snapshot per request, and a 507 above a WebDAV-specific cap.
- **How to migrate (Before → After):**
  ```rust
  // After (sketch)
  let locks = ctx.locks.snapshot();                              // one sweep
  let mut out = String::with_capacity(256 + 768 * children.len());
  let _ = write!(out, "<D:getcontentlength>{}</D:getcontentlength>", e.size);
  ```

### R-22 · Optimization · Medium — uniffi's default `cargo-metadata` feature stays linked even after HANDOFF Task 10

- **Location:** `crates/conduit-ffi/Cargo.toml:22`.
- **What the code does today:** `uniffi = { version = "0.33", features = ["tokio", "cli"] }` with default features on.
- **Why it's flawed:** Task 10 plans to gate `cli`. With defaults still on, `cargo_metadata`, `semver`, `serde`, `serde_json`, `camino` and their helpers remain normal dependencies of the shipped library (`cargo tree` shows 126 third-party crates today). The static library is 91.8 MiB per architecture and the dylib 3.2 MiB (baseline). The share of these crates is unmeasured: `nm --size-sort -S` on the static library before and after would give it.
- **Use this instead:** default features off.
- **How to migrate (Before → After):**
  ```toml
  # After (sketch; verify with cargo tree -e normal -p conduit-ffi)
  uniffi = { version = "0.33", default-features = false, features = ["tokio", "macro-scaffolding"] }
  [features]
  bindgen = ["uniffi/cli", "uniffi/cargo-metadata"]
  ```

### R-23 · Loophole · Low — Two mutex-poisoning policies; one silently skips work

- **Location:** `conduit-transport/src/bridge.rs:318,351,367,385`; `usb_watch.rs:144,267`; `conduit-ffi/src/files.rs:365`; `conduit-ffi/src/adb_bridge.rs:124,132`; `conduit-ffi/src/lib.rs:744-750`.
- **What the code does today:**
  ```rust
  self.window.lock().map(|w| w.allowance()).unwrap_or(0)
  ...
  if let Ok(mut slot) = self.webdav.lock() { slot.take(); }
  ```
  Fourteen other sites use `unwrap_or_else(|e| e.into_inner())`.
- **Why it's flawed:** once a lock is poisoned, the first style skips the work: a bridge stream's allowance is 0 forever and it hangs with no close; the `adb track-devices` child is not killed at quit; "stop WebDAV server" does nothing. Poisoning needs a panic under the lock, which is rare, but the result is a silent hang.
- **Use this instead:** one helper, the idiom the cache already uses.
- **How to migrate (Before → After):**
  ```rust
  // After
  pub(crate) fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> { m.lock().unwrap_or_else(|p| p.into_inner()) }
  ```

### R-24 · Optimization · Low — `p256` is built with default features; only ECDH is used

- **Location:** root `Cargo.toml:25`; the only user is `conduit-protocol/src/ecdh.rs`.
- **What the code does today:** `p256 = { version = "0.13", features = ["ecdh"] }`.
- **Why it's flawed:** the defaults pull in `ecdsa`, `rfc6979`, `signature`, `der`, `pem-rfc7468`, `base64ct`, `pkcs8` and `spki` for code no call path reaches. Size effect unmeasured. Replacing the curve library is not an option: `ring` and `aws-lc` are new heavy dependencies (rule 10) and x25519 would break the v3 wire format.
- **Use this instead:** default features off. Needs one `cargo check` to confirm nothing else relied on them.
- **How to migrate (Before → After):**
  ```toml
  p256 = { version = "0.13", default-features = false, features = ["ecdh"] }
  ```

### R-25 · Loophole · Low — Security lifetimes use a monotonic clock that pauses during sleep (plausible)

- **Location:** `conduit-transport/src/pairing.rs:178`; `conduit-webdav/src/locks.rs:70-71,92`.
- **What the code does today:** `let deadline = Instant::now() + ttl;` for the 120 s pairing window.
- **Why it's flawed:** if the monotonic clock does not advance while the Mac sleeps, a pairing QR stays valid across a lid-close of any length, which widens the window pass-1 F-01 depends on. Same for WebDAV lock timeouts.
- **Use this instead:** wall-clock time for security lifetimes only.
- **How to migrate (Before → After):**
  ```rust
  // After (sketch)
  let wall_deadline = SystemTime::now() + ttl;
  // in the accept loop: if SystemTime::now() >= wall_deadline { return Err(TransportError::Timeout) }
  ```

### R-26 · Optimization · Low — The video pump thread wakes five times a second for the client's whole life

- **Location:** `conduit-ffi/src/media.rs:316-317`; `conduit-transport/src/media.rs:163-181`.
- **What the code does today:** `while !stop.load(Ordering::Acquire) { if let Some(chunk) = queue.pop_timeout(Duration::from_millis(200)) {`. The subscription is created when the store attaches, so the thread exists with no stream.
- **Why it's flawed:** about 432,000 idle wakeups a day only to poll a stop flag. Power cost unmeasured (`top -stats pid,idlew`). It is the Mac-side twin of R-65.
- **Use this instead:** block on the queue's existing condition variable and have `cancel()` close the queue.
- **How to migrate (Before → After):**
  ```rust
  // After (sketch)
  while let Some(chunk) = queue.pop_blocking() { ... }      // None once queue.close() is called
  ```

### R-27 · Simplification · Low — Boolean parameters and an over-wide `pub` surface

- **Location:** `conduit-vfs/src/backend.rs:21,27,28`; `conduit-webdav/src/dav.rs:472,670,733`; `conduit-transport/src/lib.rs:23-31`.
- **What the code does today:** `fn write_open(&self, path, expected_size: u64, overwrite: bool)`, `fn delete(&self, path, recursive: bool)`. `lib.rs` re-exports 13 internals (`pump_frames`, `RecvWindow`, `Backoff`, ...) with no user outside the crate's own tests.
- **Why it's flawed:** pass-1 F-11 is literally `rename(.., false)` and `write_bytes(.., false)` at call sites that cannot be read without the signature. Each unused re-export is API another consumer could start to depend on.
- **Use this instead:** two-variant enums and `pub(crate)`.
- **How to migrate (Before → After):**
  ```rust
  // After (sketch)
  pub enum IfExists { Fail, Replace }   pub enum Depth { Single, Recursive }
  backend.write_open(&remote, size, IfExists::Replace)
  ```

### R-28 · Simplification · Low — Split `dav.rs` (1,046 lines, eleven verbs)

- **Location:** `conduit-webdav/src/dav.rs`.
- **What the code does today:** shared plumbing, PROPFIND with its XML, GET, PUT/MKCOL/DELETE, COPY/MOVE and LOCK share one file; the same `where R: AsyncBufRead + Unpin + Send, W: AsyncWrite + Unpin + Send` bound is repeated six times.
- **Why it's flawed:** pass-1 F-11, F-12 and F-13 all sit in the 180-line transfer block, next to XML building, with four staged-write loops hidden in it.
- **Use this instead:** a `dav/` module: `mod.rs` (context, dispatch), `propfind.rs`, `get.rs`, `write.rs` (with the single staged-write helper from pass 1), `transfer.rs`, `lock.rs`.
- **How to migrate (Before → After):** pure moves, one file per commit, with `tests/loopback.rs` as the gate. Add `trait Conn: AsyncBufRead + AsyncWrite + Unpin + Send` to drop the six `where` blocks.

### R-29 · Simplification · Low — Small helpers duplicated across crates

- **Location:** hex encode at `conduit-protocol/src/ecdh.rs:94`, `conduit-ffi/src/pairing.rs:12`, `conduit-webdav/src/auth.rs:27`, `conduit-webdav/src/locks.rs:42`; constant-time compare at `conduit-webdav/src/auth.rs:52-60`; package grammar at `conduit-protocol/src/apps_camera.rs:54` and `conduit-transport/src/hooks.rs:276`.
- **What the code does today:** four hex encoders, a hand-rolled constant-time compare that relies on `std::hint::black_box`, and two package-name validators.
- **Why it's flawed:** two package grammars can disagree about what reaches an adb argument list. `black_box` is documented as a hint, not a guarantee; the protocol crate already uses `subtle` for the same job.
- **Use this instead:** export `hex_lower`, `ct_eq` and `is_valid_package` from `conduit-protocol`, which every crate already depends on.
- **How to migrate (Before → After):**
  ```rust
  // Before (webdav/auth.rs)
  constant_time_eq(&decoded, &self.expected)
  // After
  conduit_protocol::ct_eq(&decoded, &self.expected)
  ```

---

## 3. macOS app (PC Mode, controllers, UI)

Paths are under `macos/Conduit/`. Read in full by the review pass: the five `PcMode*` controllers, `PhoneTaskClient`, `Helpers/PhoneTasks`, `FreeformSettingsGuard`, `FloatingToastController`, `NotificationStore`, `ClipboardController`, `HotkeyCenter`, `ShortcutCoordinator`, `AppCatalogStore`, `CameraRecordingController`, `AppWindowController`, `ScrcpyWindowLocator`, `Scrcpy/ScrcpyCommandBuilder`. Read in part: `CameraController`, `Helpers/TileEngine`, `Scrcpy/ScrcpyConfig`, `PhoneQuickActions`, `AdbRunner`. `UI/` was sampled, not read in full; `PixelComponents`, `PixelIcon`, `PixelPalette`, `PixelTypography`, `ThemeStudioCard`, `AlertsView`, `CameraRecordingPanel` and `SendToPhoneSheet` were not opened. The cited lines of R-30 to R-42 were re-opened, except R-38 (`TileEngine`).

### R-30 · Loophole · Medium — A task snapshot with an empty first half is treated as "no windows" and starts a repair that hides every window (plausible)

- **Location:** `PhoneTaskClient.swift:58-62`; `Helpers/PhoneTasks.swift:241-248`; `PcModeController.swift:575-618`; `AdbRunner.swift:146-153`.
- **What the code does today:** the 1 s poll runs two shell commands joined by a marker and parses whatever comes back:
  ```swift
  let out = try await PhoneShell.run(serial: serial, PhoneShellCommand.taskSnapshot, timeout: 4,
                                       outputLimit: 128 * 1024, checkRefusal: false)
  return PhoneTaskSnapshot.parse(out)
  ```
  `parse` returns `[PhoneTask]` and cannot fail. The desktop check then runs `let raise = windows.filter(\.isVisible)` and `try? await tasks.restoreDesktop(serial: serial, display: display, raising: raise)`.
- **Why it's flawed:** the shell's exit status is the last command's. If the stack-list half prints nothing parseable (a system hiccup, or an OS update that renames the `RootTask` line) the call still succeeds, `parse` returns `[]`, the taskbar empties, and after two polls the desktop repair runs with nothing to raise: every user window goes behind the desktop, again every 5 s, with no error. Output cut at `outputLimit` sets a private flag the caller never sees. The logic is confirmed; provoking the empty half needs a device.
- **Use this instead:** a throwing parser. A real phone always has at least one root task, so zero roots is a parse failure that feeds the existing failure counter.
- **How to migrate (Before → After):**
  ```swift
  // After (sketch)
  guard let range = out.range(of: PhoneTaskSnapshot.marker) else { throw PhoneShellError.failed("task snapshot: marker missing") }
  guard let snap = PhoneTaskSnapshot.parseChecked(out, marker: range) else {     // nil when rootCount == 0
      throw PhoneShellError.failed("task snapshot: no RootTask lines")
  }
  return snap.tasks
  ```
  Add `truncated` to `AdbResult`, and have the desktop check skip repairs when the same poll emptied `windows`.

### R-31 · Loophole · High — A failed phone-settings restore is discarded; the UI goes idle with nothing shown

- **Location:** `PcModeController.swift:153-171,445,450,499-509`; `FreeformSettingsGuard.swift:56-58`.
- **What the code does today:**
  ```swift
  @discardableResult
  func restore(serial: String) async -> Bool {
  ```
  ```swift
  if let serial {
      await freeform.restore(serial: serial)
      try? await tasks.removeDesktops(serial: serial, display: 0)
  }
  windows = []
  transition(.ended)
  ```
- **Why it's flawed:** the most common unexpected end is an unplug, which is exactly when restore returns `false`. Nobody reads the result, so the phase goes idle while the phone keeps `enable_freeform_support` and `force_desktop_mode_on_external_displays` changed, and possibly its display powered off. The only record is a journal the user cannot see. Rule 9 says never assume a settings write worked. `serial` is also never cleared (its only assignment is at `:120`), so at quit a dead bridge serial from an earlier session is preferred over the live USB one, and a journal for a phone that never returns is retried every 30 s forever.
- **Use this instead:** a typed outcome that is published. `pendingRestore` on the controller, shown on the PC Mode card with a "Restore now" action.
- **How to migrate (Before → After):**
  ```swift
  // After (sketch)
  switch await freeform.restore(serial: serial) {
  case .clean: pendingRestore = nil
  case .unreachable, .partial(let left):
      pendingRestore = .init(left: left)
      lastError = "Your phone's window settings were not put back yet. Reconnect the phone; Conduit will retry."
  }
  ```
  Clear `serial` on `.idle`. Pass-1 F-34 is the same defect in the probe script; one restore routine with read-back would serve both.

### R-32 · Replacement · High — Queued window actions outlive the session; four hand-rolled `Task` chains

- **Location:** `PcModeController.swift:247-268,484-495`; `PhoneQuickActions.swift:187-198`; `PcModeTrayController.swift:589-603`.
- **What the code does today:**
  ```swift
  let previous = actionChain
  actionChain = Task { [weak self] in
      await previous?.value
      var ok = true
      do {
          try await op(tasks, serial, display)
  ```
  Teardown awaits the desktop repair and scrcpy, never `actionChain`.
- **Why it's flawed:** `serial` and `display` are captured at click time and the operation runs with no check that the session still owns that display. Actions queued behind a slow phone (4 to 8 s timeouts each) keep firing after Stop, at a destroyed display id or at the next session. The same chain is copied four times (`actionChain`, `screenOffChain`, `PhoneQuickActions.chain`, `volumeChain`) and none can be cancelled or bounded.
- **Use this instead:** one serial queue built on `AsyncStream.makeStream` with a single consumer task, `cancelAll()` on teardown, and a session token checked before each operation.
- **How to migrate (Before → After):**
  ```swift
  // After (sketch)
  @MainActor final class SerialTaskQueue {
      private let (stream, cont) = AsyncStream.makeStream(of: (@MainActor @Sendable () async -> Void).self)
      private var worker: Task<Void, Never>?
      init() { worker = Task { [stream] in for await job in stream { if Task.isCancelled { break }; await job() } } }
      func enqueue(_ job: @escaping @MainActor @Sendable () async -> Void) { cont.yield(job) }
      func cancelAll() { worker?.cancel(); cont.finish() }
  }
  // perform: actions.enqueue { guard self.phase.display?.displayId == display else { completion?(false); return }; ... }
  // teardown: actions.cancelAll(); actions = SerialTaskQueue()
  ```
  With R-04 in place the session token is the session epoch.

### R-33 · Loophole · Medium — Two owners of "phone screen off"; only one is journalled and they disagree

- **Location:** `PhoneQuickActions.swift:19-21,76-82`; `ShortcutCoordinator.swift:222-236`; `PcModeController.swift:290-332`.
- **What the code does today:** `PhoneQuickActions` holds `private(set) var isScreenOff = false` in memory. The shortcut routes on `if pcMode.isActive { let on = !pcMode.isScreenOff ...} else { phone.toggleScreenOff(...) }`. Only the PC Mode path writes the restore journal.
- **Why it's flawed:** a screen-off from the Mirror shortcut has no journal, so after a crash or force-quit the phone's panel stays off and the next launch has nothing to replay (the stuck panel needs a device to confirm). The two flags are independent: screen off by shortcut, then start PC Mode, and PC Mode believes the screen is on. The pass-1 cut list covers the duplicated fallback code; this is duplicated state.
- **Use this instead:** one `PhoneScreenPower` actor wrapping the existing journal calls, used by both paths.
- **How to migrate (Before → After):**
  ```swift
  // Before
  isScreenOff = on; applyScreenPower(screenOn: !on, announce: true)
  // After (sketch)
  let result = await screenPower.set(off: on, serial: serial, owner: .shortcut)   // journals, sends, reads back
  ```

### R-34 · Loophole · Medium — The hotspot guard is keyed on the tunnel route, so it is off when the tunnel runs over USB

- **Location:** `AppEnvironment.swift:127-130`; `PcModeTrayController.swift:516-528`; `PhoneQuickActions.swift:124-132`.
- **What the code does today:**
  ```swift
  var isPhoneHotspotLink: Bool {
      guard case .wifi(let host, _) = tunnel.activeRoute else { return false }
  ```
- **Why it's flawed:** since the USB auto-upgrade commit the tunnel moves to USB whenever the cable is in, while the Mac can still be using the phone's hotspot for internet. The guard is then false, and the Quick Settings Wi-Fi and Airplane tiles go straight to the phone with no confirmation. Project rule 11 exists because this can cut the Mac's only link. (Whether the hotspot actually drops depends on the phone.) HANDOFF 7.4 item 19 tracks an untested live press; this is a logic gap.
- **Use this instead:** detect the hotspot independently of the route: the Mac's Wi-Fi gateway compared with the phone's last `sys.lan` answer, which is also asked over USB.
- **How to migrate (Before → After):**
  ```swift
  // After (sketch)
  let hotspot = environment.lanDiscovery.macIsOnPhoneHotspot       // gateway ∈ sys.lan addresses
  if toggle.cutsWirelessLink(turningOn: on, phoneHotspot: hotspot) && (isWirelessSession() || hotspot) { /* confirm */ }
  ```

### R-35 · Loophole · Medium — A monitor unplug or rearrange reuses a layout plan computed once at start

- **Location:** `PcModeTaskbarController.swift:315-318,368-385`; `PcModeController.swift:112-121`.
- **What the code does today:** the screen-parameters observer calls `applyVisibility()`, which uses `plan.taskbarFrame`. `plan` is assigned only in `start()`.
- **Why it's flawed:** if the chosen screen is unplugged or changes resolution, the taskbar and every popover are placed at the coordinates of a screen that no longer exists, while macOS moves the scrcpy window on its own. The virtual display size no longer matches. Nothing tells the user. (Stale reuse confirmed; the visual result needs a run.)
- **Use this instead:** recompute the plan on the notification; if it differs, end the session with a clear message.
- **How to migrate (Before → After):**
  ```swift
  // After (sketch)
  guard let self, sessionActive else { return }
  if pcMode.screenLayoutStillMatchesPlan() { applyVisibility() }
  else { pcMode.stop(reason: "The display PC Mode was running on changed. Start PC Mode again.") }
  ```

### R-36 · Loophole · Medium — `.launching` has no deadline, and `ScrcpySessionManager.start` can return without launching

- **Location:** `PcModeController.swift:454-471`; `ScrcpySessionManager.swift:310`.
- **What the code does today:** `guard sessions[key] == nil, launching[key] == nil else { return }` returns silently. PC Mode leaves `.launching` only when scrcpy prints a line matching `New display: WxH/DPI (id=N)`.
- **Why it's flawed:** if that line never comes (a scrcpy log change, the Homebrew fallback binary, or the silent return because the key is still registered) the status reads "Starting the virtual display…" forever with no error. Pass-1 F-56 is the zombie registration; this is the caller that cannot detect it.
- **Use this instead:** make the no-op a thrown error and add a launch deadline.
- **How to migrate (Before → After):**
  ```swift
  // After (sketch)
  try await scrcpy.start(...)          // now throws LaunchError.alreadyRunning
  launchDeadline = Task { [weak self] in
      try? await Task.sleep(for: .seconds(15))
      guard let self, !Task.isCancelled, self.phase == .launching else { return }
      self.lastError = "scrcpy did not report the PC Mode display"; self.stop()
  }   // cancelled in displayReady and on .idle
  ```

### R-37 · Simplification · Medium — `PhoneTaskClient.resize` coalescing cannot run, and would report success for a dropped request

- **Location:** `PhoneTaskClient.swift:238-248`; `PcModeController.swift:254-259`.
- **What the code does today:**
  ```swift
  pendingResize = (serial, entries)
  guard !resizeInFlight else { return }
  ```
  Its only caller goes through `perform`, which awaits the previous action first.
- **Why it's flawed:** `perform` serialises everything, so `resizeInFlight` is always false on entry and the coalescing is dead. If it ever did trigger, the replaced caller would return without throwing and the tiler would record a resize that was never sent. That is three stacked serialisation layers, one dead and one wrong.
- **Use this instead:** delete the actor-level state and keep one layer (the tiler's queue on top of R-32's serial queue).
- **How to migrate (Before → After):**
  ```swift
  // After
  func resize(serial: String, entries: [(taskId: Int, bounds: PixelRect)]) async throws {
      _ = try await PhoneShell.run(serial: serial, PhoneShellCommand.resize(entries))
  }
  ```

### R-38 · Loophole · Medium — Focus re-sends bounds from the last poll, which can undo a tile (plausible)

- **Location:** `PhoneTaskClient.swift:133-143`; `Helpers/TileEngine.swift:188-194,238-247`.
- **What the code does today:** focus builds `.init(component: launcher, taskId: window.taskId, bounds: window.bounds)` from the previous poll's task and the raise command re-applies those bounds. `TileTracker.target(of:)` has no callers.
- **Why it's flawed:** a taskbar click that lands after a tile resize but before the next poll raises the window with its pre-tile bounds. The tiler then records a resize that worked as ignored, and a second occurrence drops the window from tiling for the rest of the session.
- **Use this instead:** raise with the tracker's pending target when one exists; the unused accessor already returns it.
- **How to migrate (Before → After):**
  ```swift
  // After (sketch)
  pcMode.focus(window.withBounds(tiling.pendingTarget(of: window.taskId) ?? window.bounds))
  ```

### R-39 · Simplification · Medium — Four toast and preview panels re-implement the same shell

- **Location:** `FloatingToastController.swift:367-381,482-508`; `HandoffToastPanel.swift:242-256`; `ScreenshotPreviewPanel.swift:242-256`; `PcModeTaskbarPanels.swift:279-290,371-382`; `HandoffController.swift:325-331`.
- **What the code does today:** `roundedMask(radius:)` exists in all four files, the sleep-then-dismiss task in three, and two hover-tracking effect-view subclasses. Handoff dismissal is routed through the owner:
  ```swift
  toast.onDismiss = { [weak self, weak toast] in
      guard let self, let toast, toast === self.panel else { return }
      self.closePanel()
  }
  ```
- **Why it's flawed:** about 120 duplicated lines (estimate). Because the owner hides the panel instead of the panel hiding itself, an orphaned toast has no working dismiss path, which is pass-1 F-26.
- **Use this instead:** one `ConduitToastPanel: NSPanel` base that owns the single effect view, the mask, hover pause, auto-dismiss, and a `dismiss()` that always orders itself out and then notifies. It stays non-activating with one `NSVisualEffectView`, as rule 9 requires. Retires F-26.
- **How to migrate (Before → After):**
  ```swift
  // After (sketch)
  final class HandoffToastPanel: ConduitToastPanel { ... }
  toast.onDidDismiss = { [weak self, weak toast] in if toast === self?.panel { self?.panel = nil } }   // panel already hid itself
  ```

### R-40 · Optimization · Medium — Poll loops: no backoff after failure, an unsequenced second reader, cancellation does not stop the child

- **Location:** `PcModeController.swift:540-561`; `PcModeTrayController.swift:276-287,328-337`; `AdbRunner.swift:37-39`.
- **What the code does today:**
  ```swift
  } catch {
      failures += 1
      if failures == 3 { self.pollFailed(error) }
  }
  try? await Task.sleep(for: self.nextPollDelay(interval))
  ```
- **Why it's flawed:** after the third failure the poll keeps spawning `adb` every second for as long as scrcpy lives. The tray's read-back and its 3 s poll both apply system state with no ordering, so an older read can flip a tile back. Cancelling the task does not stop an `adb` already running. The baseline measures PC Mode at 0.78% CPU and 3.5 idle wakeups/s for the Conduit process only and lists the `adb` children as not measured, so the per-spawn cost is unmeasured.
- **Use this instead:** exponential backoff on failure (1 s to 8 s), a single reader with "read now" pokes through an `AsyncStream<Void>`, and `withTaskCancellationHandler` terminating the process in the shared runner (pass-1 section 5.2 item 3; this adds cancellation and backoff to its requirements).
- **How to migrate (Before → After):**
  ```swift
  // After (sketch)
  let delay = failures == 0 ? self.nextPollDelay(interval) : min(interval * (1 << min(failures, 3)), .seconds(8))
  do { try await Task.sleep(for: delay) } catch { return }
  ```

### R-41 · Loophole · Low — `try?` turns an RPC failure into "no data", wiping known permission state

- **Location:** `NotificationStore.swift:170-175`; `UI/SettingsView.swift:337,374`.
- **What the code does today:** `let p = try? await client.getPermissions()` then `self.permissions = p`.
- **Why it's flawed:** a timeout during an automatic refresh replaces a known "Notification access: not granted" with nil, so the checklist and its Restricted Settings guidance disappear. Rule 9 asks for honest reporting.
- **Use this instead:** keep the last good value and store the error beside it.
- **How to migrate (Before → After):**
  ```swift
  // After (sketch)
  do { self.permissions = try await client.getPermissions(); self.permissionsError = nil }
  catch { self.permissionsError = Self.message(for: error) }
  ```

### R-42 · Loophole · Low — A cancelled app-catalogue load can overwrite the new load's error state

- **Location:** `AppCatalogStore.swift:34-36,48-52`.
- **What the code does today:**
  ```swift
  } catch {
      self?.lastError = Self.message(for: error)
  }
  guard let self, !Task.isCancelled else { return }
  ```
- **Why it's flawed:** the cancellation check comes after the catch, so the replaced task's failure lands after the new task cleared `lastError`, and a stale error shows over a good list.
- **Use this instead:** check cancellation inside the catch.
- **How to migrate (Before → After):**
  ```swift
  // After
  } catch { guard !Task.isCancelled else { return }; self?.lastError = Self.message(for: error) }
  ```

### R-43 · Optimization · Low — Tab switches rebuild each section and re-run its RPCs in `onAppear`

- **Location:** `UI/WorkspaceView.swift:52-54`; `UI/FilesView.swift:97-102`; `UI/SettingsView.swift:47-51`.
- **What the code does today:** `sectionContent(selection).id(selection)`, and Files does `.onAppear { if env.tunnel.state == .active { env.fileBrowser.loadDirectory(); env.fileBrowser.loadStorageSummary() } }`.
- **Why it's flawed:** each visit to Files re-lists the directory over the tunnel and resets scroll and selection; each visit to Settings sends a permissions RPC (which feeds R-41). This is the trigger that makes pass-1 F-57 fire on plain navigation. Cost per tab flip unmeasured (a counter on list calls would show it).
- **Use this instead:** load on model events, not view appearance.
- **How to migrate (Before → After):**
  ```swift
  // After (sketch)
  .onAppear { env.fileBrowser.loadIfStale() }   // no-op when loadedKey == (sessionEpoch, currentPath)
  ```

### R-44 · Optimization · Low — `TaskbarModel` is one object with 16 `@Published` properties, fed only by `storeDidChange`

- **Location:** `PcModeTaskbarController.swift:79-104,193-203`; `AppDelegate.swift:443-450`.
- **What the code does today:** route text, battery, unread count and the window list are all `@Published` on one model, refreshed from the global store-change fan-out.
- **Why it's flawed:** any single change (the ping text every 15 s) invalidates every observer of the model. The taskbar also has no data source of its own, so when HANDOFF Task 11 narrows `storeDidChange` it silently stops updating. Render cost unmeasured.
- **Use this instead:** a separate tray model observed only by the tray zone, and explicit subscriptions for the controller.
- **How to migrate (Before → After):**
  ```swift
  // After (sketch)
  TaskbarTrayZone(model: trayModel)
  // AppDelegate: pcMode.onChange = { [weak self] in self?.pcModeTaskbar.refresh(); self?.storeDidChange() }
  ```

### R-45 · Optimization · Low — Clipboard Auto-Sync encodes and hashes images on the main actor

- **Location:** `ClipboardController.swift:126-135,181-186,199-204`.
- **What the code does today:** the 0.75 s main-thread timer calls `readPayload`, which does `NSBitmapImageRep(data: tiff)` then `rep.representation(using: .png, properties: [:])`, then a SHA-256 of up to 8 MB.
- **Why it's flawed:** copying a large image with Auto-Sync on does a TIFF decode, a PNG encode and a hash synchronously on the main actor. Hitch unmeasured (a signpost around `poll()` on a Release build would show it). HANDOFF Task 12 covers the timer running while disconnected, not the work inside a tick.
- **Use this instead:** read the raw pasteboard data on main, encode and hash in a detached task, re-check `changeCount` before sending.
- **How to migrate (Before → After):**
  ```swift
  // After (sketch)
  guard connected, let client, let raw = readRaw(allowConcealed: false) else { return }
  Task { [weak self] in
      let payload = await Task.detached(priority: .utility) { raw.encoded() }.value
      guard let self, let payload, self.pasteboard.changeCount == count else { return }
      self.send(payload, with: client, auto: true)
  }
  ```

### R-46 · Replacement · Low — Recovery journal and preferences share UserDefaults under scattered string keys

- **Location:** `FreeformSettingsGuard.swift:27,164-180`; `NotificationStore.swift:59-62`; `ClipboardController.swift:36`; `TunnelModel.swift:404-421`; `PcModeController.swift:16,629-637`.
- **What the code does today:** eleven types each own string keys; three are bare (`floatingAlertsEnabled`, `hideSensitiveApps`, `clipboardAutoSync`) and the rest use a `conduit.` prefix. The PC Mode restore journal is one of them: `journalKey = "conduit.pcMode.settingsJournal"`.
- **Why it's flawed:** there is no single list of keys, so "clear on unpair" cannot be written without grepping. The journal is recovery state and a silent `try?` encode failure loses it.
- **Use this instead:** one `enum DefaultsKey: String, CaseIterable` with a typed accessor; the journal in `Application Support/Conduit/` written atomically.
- **How to migrate (Before → After):**
  ```swift
  // After (sketch)
  enum DefaultsKey: String, CaseIterable { case floatingAlerts = "conduit.alerts.floating", clipboardAutoSync = "conduit.clipboard.autoSync" }
  ConduitDefaults[.floatingAlerts] = floatingAlertsEnabled
  // journal: try data.write(to: journalURL, options: .atomic)
  ```

---

## 4. Android services and threading

All paths in this section are under `android/app/src/main/java/com/conduit/companion/`. The cited lines of R-50 to R-59 were re-opened; R-60 to R-67 are reported by the review pass and were not all re-opened.

**On coroutines.** `android/app/build.gradle.kts` declares no coroutine artifact. `kotlinx-coroutines` reaches the classpath only as a transitive dependency of the Compose runtime (236 classes survive R8 in the local `mapping.txt`), and only two `ui/` files import it. Using it in service code would need an explicit `kotlinx-coroutines-android` declaration, which rule 10 does not list. None of the replacements below needs it, and it would not help: every blocking point is a `java.net` socket, a Binder call or a file write, which a coroutine can only cancel by closing the socket, the same as a thread.

### R-50 · Loophole · Medium — Unpair, Pause and "Conduit off" do not cancel handshakes already in flight

- **Location:** `CompanionService.kt:467-474` (key copied before the handshake), `:673-682` (`swapSession`), `:977-987` (`disconnectLanSession`), `:994-1004` (`unpair`).
- **What the code does today:** `serve()` reads the key into memory, then runs a handshake that may take up to 3 s, then installs the session unconditionally:
  ```kotlin
  val secret = creds.sessionKey.copyOf()
  ...
  val prev = synchronized(sessionLock) {
      val p = currentSession
      currentSession = next
  ```
  `unpair()` disconnects the session that is current at that instant, then wipes the key file.
- **Why it's flawed:** nothing between the handshake succeeding (`:486`) and `swapSession` re-checks `paused`, `running` or the stored key. The window is the 3 s pre-auth timeout, and using it deliberately needs the session key (the Mac being unpaired); it can also happen as a plain race. A `conduit-session` thread that has already read the key and is waiting in the handshake is not tracked by anything. If its proof arrives after Unpair, a full control session authenticated with the wiped key is installed. A loopback session is never closed afterwards, because `disconnectLanSession` returns on `if (!currentSessionIsLan) return`. The same window exists for Pause (the `paused` check is before the handshake) and for a stopped service. It is also the residual hole in the fix pass 1 proposed for F-10.
- **Use this instead:** one admission epoch, incremented under `sessionLock` by every revoking action and compared when a session is installed. No dependency.
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch)
  private val admissionEpoch = AtomicInteger(0)
  private fun revokeAdmissions(): CompanionSession? = synchronized(sessionLock) {
      admissionEpoch.incrementAndGet(); detachLocked()
  }                                   // called by unpair, setPaused(true), credentialsChanged, onDestroy
  // serve(): val epoch = admissionEpoch.get()   BEFORE keyStore.load()
  private fun swapSession(next: CompanionSession, isLan: Boolean, epoch: Int): Boolean {
      val prev = synchronized(sessionLock) {
          if (epoch != admissionEpoch.get() || paused || !running) return false
          currentSession.also { currentSession = next; currentSessionIsLan = isLan }
      }
      if (prev !== next) prev?.close(); return true
  }
  ```
  In `unpair()`, wipe the key before disconnecting. Apply the same epoch test before a bridge session is registered.

### R-51 · Loophole · Medium — `SecureKeyStore`'s lock is per instance, and every caller makes a new instance

- **Location:** `SecureKeyStore.kt:122,126,161,166`; instances created at `CompanionService.kt:342,999`, `PairingSessionManager.kt:64,83`, `QrPairActivity.kt:455`.
- **What the code does today:**
  ```kotlin
  private val lock = Any()
  fun load(): StoredCredentials? = synchronized(lock) {
  ```
  and callers write `SecureKeyStore(context.filesDir).wipe()`.
- **Why it's flawed:** each call locks a fresh object, so the `synchronized` blocks exclude nothing between threads. `wipe()` on one thread can interleave with `save()` on the pairing thread; a `deleteKey()` that lands after the encrypt leaves a blob that can never be decrypted, and the phone then reads as unpaired with no error. `load()` can also read the file during a non-atomic write. This is the phone-side twin of pass-1 F-02. Separately, `CompanionService.kt:344` (`keyStore.load()?.wipe()`) does a file read and a Keystore decrypt on the main thread in `onStartCommand`, and is redundant because the accept loop loads the key as its first step.
- **Use this instead:** a process-wide lock, or one app-scoped instance.
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch)
  class SecureKeyStore(...) {
      private companion object { val LOCK = Any() }
      fun load() = synchronized(LOCK) { ... }
  }
  // CompanionService.startServerIfNeeded: delete `keyStore.load()?.wipe()`
  ```

### R-52 · Replacement · Medium — A reader waiting on the write lock is outside the 15 s read timeout (stall plausible)

- **Location:** `CompanionSession.kt:51,86,131-143,445-448`; `AdbBridgeSession.kt:97,109`.
- **What the code does today:** the reader thread answers pings itself, and every writer shares one fair lock around a blocking socket write that has no timeout:
  ```kotlin
  FrameKind.Ping -> write(Frame(FrameKind.Pong, frame.streamId))
  ...
  writeLock.withLock { ProtocolCodec.writeEncrypted(output, session, frame) }
  ```
- **Why it's flawed:** `soTimeout` bounds only `read()`. If the Mac stops draining while a video or RPC writer holds the lock, the reader queues on the lock to send its PONG and is no longer in `read()`, so the phone has no liveness check of its own. Every other writer queues behind it: the camera thread (so a posted `stop()` cannot run and the camera stays open) and the notification and telemetry push executors. For context, ping p95 is 23.11 ms under upload and 39.35 ms under download against 7.12 ms idle (`docs/perf/baseline-2026-12-05.md`, USB rows); how much of that is this lock, as opposed to the Mac-side writer HANDOFF Task 9 targets, is unmeasured. The stall is also unmeasured: suspend the Mac app during a wireless camera stream and time how long the phone reports a connected client.
- **Use this instead:** a bounded `tryLock`; a timeout means the peer is dead. Optional second step: one writer thread per session that drains a control queue before a media queue (the phone-side counterpart of HANDOFF Task 9).
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch, step 1)
  private inline fun <T> locked(block: () -> T): T {
      if (!writeLock.tryLock(WRITE_STALL_MS, TimeUnit.MILLISECONDS)) { close(); throw SocketTimeoutException("write stalled") }
      try { return block() } finally { writeLock.unlock() }
  }
  // use locked { } in write(), sendChunk() and handleRpc(); the same helper in AdbBridgeSession.write()
  ```

### R-53 · Loophole · Medium — A stream waiting for phone consent has no timeout, and a prompt that cannot be shown is not reported

- **Location:** `CompanionService.kt:178-189`; `WirelessMirrorStreamer.kt:52-61`; `WirelessCameraStreamer.kt:95-101`.
- **What the code does today:**
  ```kotlin
  runCatching { startActivity(intent) }
  postMediaPrompt(MEDIA_MIRROR_PROMPT_ID, MirrorConsentActivity::class.java, streamId)
  ...
  if (!nm.areNotificationsEnabled()) return
  ```
  The streamer sets `awaitingConsent = true` and returns `MediaPhase.AwaitingConsent`.
- **Why it's flawed:** with notifications disabled and the app in the background, the activity start is blocked, no notification is posted, and nothing is reported back. The stream stays in `AwaitingConsent` until the Mac cancels or the session dies. The same happens after the prompt notification times out or is swiped away. Rule 9 requires missing access to be reported.
- **Use this instead:** make the prompt function return whether anything was shown, and arm a timeout on the streamer's handler.
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch): requestConsent: (Int) -> Boolean
  awaitingConsent = true
  if (!requestConsent(callbacks.streamId)) { finish(StopReason.PermissionMissing); return@post }
  handler.postDelayed(consentTimeout, PROMPT_TIMEOUT_MS)   // Runnable { if (awaitingConsent) finish(StopReason.ConsentDenied) }
  // teardown(): handler.removeCallbacks(consentTimeout); same for the camera's `pending`
  ```

### R-54 · Loophole · Medium — Find My Phone leaves the alarm volume at maximum if the process dies while ringing

- **Location:** `TelemetryBridge.kt:294-295,308-310,348-352`.
- **What the code does today:** the pre-ring volume is kept only in a field:
  ```kotlin
  private var savedVolume: Int? = null
  ...
  private fun restoreVolume() {
      val v = savedVolume ?: return
  ```
- **Why it's flawed:** a crash (pass-1 F-15 and F-28 are reachable crash paths), an OEM kill or a force-stop during a ring loses the saved value. The alarm stream stays at maximum, and the next ring records that maximum as the original.
- **Use this instead:** persist the pre-ring volume in the existing preferences file before raising it; restore and clear it on stop and at the next service start.
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch)
  if (savedVolume == null) savedVolume = platform.alarmVolume.also(platform::rememberVolume)  // prefs.putInt(...).apply()
  // restoreVolume(): platform.forgetVolume()
  // TelemetryBridge.start(): platform.pendingVolume()?.let { platform.setAlarmVolume(it); platform.forgetVolume() }
  ```

### R-55 · Replacement · Medium — Listener state is three loose flags; "bind keeps failing" cannot be represented

- **Location:** `CompanionService.kt:372-377,386-391,436-437,800-806`.
- **What the code does today:** `running` (instance), `isRunning` and `isLanListening` (static) are written independently. On a bind failure:
  ```kotlin
  } catch (_: IOException) {
      isLanListening = false
      nsdAdvertiser?.stop()
      sleepQuietly(BIND_RETRY_MS)
      continue
  }
  ```
  After the loop the thread writes `isLanListening = false` again.
- **Why it's flawed:** three defects beyond the retry backoff HANDOFF 7.4 item 7 tracks. (1) A permanent bind failure shows the normal notification and reports "on" while the port is closed. (2) The accept thread is never joined, so a destroyed service's thread can finish its retry sleep after a new instance starts and overwrite the new instance's `true` with its trailing `false` (plausible; needs a restart test). (3) `nsdAdvertiser` is a plain `var` cleared on the main thread and read on the accept thread.
- **Use this instead:** one immutable state value, written only by the accept loop that owns the current token.
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch)
  sealed interface ListenerState { object Stopped; object Loopback; object Lan; data class BindFailing(val attempts: Int) }
  private val listener = AtomicReference<Pair<Any?, ListenerState>>(null to Stopped)       // (owner token, state)
  private fun publish(owner: Any, s: ListenerState) =
      listener.updateAndGet { if (it.first === owner || s !is Stopped) owner to s else it }
  val isLanListening get() = listener.get().second is Lan     // notification and state provider also show BindFailing
  ```

### R-56 · Simplification · Medium — Every network event closes and rebinds a listener that did not need it (plausible)

- **Location:** `CompanionService.kt:69-72,660-671`; bind at `:367`.
- **What the code does today:**
  ```kotlin
  private val networkRebind = Runnable {
      forceNsdRefresh.set(true)
      triggerRebind(disconnectLanSessions = false)
  }
  ```
  `triggerRebind` increments the generation and closes the server socket.
- **Why it's flawed:** the LAN bind is the wildcard address, which should already accept on interfaces that appear later (standard socket behaviour, not checked on this OEM build), and the loopback bind does not depend on networks at all. Each debounced Wi-Fi, tether or hotspot event therefore tears down a working listener, drops its backlog, runs a Keystore decrypt and leaves the port closed until the rebind, at exactly the moment the Mac is redialling. HANDOFF Task 7 plans to skip this when Wireless Mode is off; the rebind is unnecessary when it is on as well. Gap length unmeasured: `perf-baseline.sh mini` failover cycles would show it.
- **Use this instead:** on network events refresh only the mDNS advert. Rebind only when the listening address can change: the wireless toggle, pairing and unpair.
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch)
  private val networkRebind = Runnable {
      val adv = nsdAdvertiser ?: return@Runnable
      if (isLanListening) nsdIo.execute { adv.refresh(enabled = true, peerId = advertisedPeerId, port = PORT) }
  }
  ```
  If pass-1 F-08's interface check is adopted, it runs per accepted socket and needs no rebind either.

### R-57 · Loophole · Medium — Blocking I/O under locks that the main thread also takes (four sites)

- **Location:** `PairingSessionManager.kt:53-59` (callers `MainActivity.kt:194,211`); `AdbBridgeController.kt:130-141`; `TelemetryBridge.kt:298-299,305-320`; `ScreenshotObserverBridge.kt:78-91,217-225`.
- **What the code does today:**
  ```kotlin
  synchronized(lock) { refreshFromDiskLocked(appCtx) }      // file read + Keystore decrypt
  ...
  if (next != old) { store.save(next); current = next }     // SharedPreferences commit() inside the lock
  ```
  `RingController` plays the ringtone inside `synchronized(this)` while `isRinging` is a synchronized getter read when the service notification is built.
- **Why it's flawed:** main-thread callers wait on disk, Keystore and Binder work done by another thread: cancelling pairing waits behind a Keystore decrypt, building the notification waits behind ringtone start, and every `sys.hello` waits behind an fsync. Durations unmeasured; a trace section around each lock acquire on the main thread would give them.
- **Use this instead:** decide under the lock, do the I/O outside it, publish an immutable snapshot.
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch)
  private val snap = AtomicReference(Snapshot(false, null, null, null, null))
  fun currentSnapshot() = snap.get()
  fun refreshAsync(...) = ioExecutor.execute {
      val c = SecureKeyStore(dir).load()
      snap.updateAndGet { it.copy(isPaired = c != null, peerId = c?.peerId, deviceName = c?.deviceName) }
      c?.wipe(); onDone()
  }
  // RingController: @Volatile private var ringing; AdbBridgeController: save under a separate ioLock
  ```

### R-58 · Replacement · Medium — Error status depends on exception message text

- **Location:** `AndroidVfsBackend.kt:103-110,244-246`; `DeviceCodec.kt:348-353,371-376`; `Wire.kt:34,71`.
- **What the code does today:**
  ```kotlin
  val m = e.message.orEmpty()
  return when {
      m.contains("ENOSPC") || m.contains("No space left") -> Rpc.STATUS_INSUFFICIENT_STORAGE
  ```
  and `if (e.message == "bytes too long") throw DeviceException(Rpc.STATUS_PAYLOAD_TOO_LARGE, ...)`.
- **Why it's flawed:** the status sent to the Mac depends on the platform library's wording and on a literal in `Wire.kt` that nothing ties to its two readers. Rewording either turns a 507 or 413 into a 500 or 400 with no test failing. Unlisted errnos (`EDQUOT`, `EROFS`, `ENAMETOOLONG`) all become 500, which the Mac shows as a generic failure.
- **Use this instead:** typed causes. On Android the `IOException` carries an `android.system.ErrnoException` cause; compare `errno` with `OsConstants`, behind the existing platform seam so the JVM tests still run. A `PayloadTooLargeException` subclass for the wire reader.
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch)
  private fun ioStatus(e: IOException) = when (platform.errnoOf(e)) {     // (e.cause as? ErrnoException)?.errno
      OsConstants.ENOSPC, OsConstants.EDQUOT -> Rpc.STATUS_INSUFFICIENT_STORAGE
      OsConstants.EACCES, OsConstants.EPERM, OsConstants.EROFS -> Rpc.STATUS_FORBIDDEN
      else -> if (e is FileNotFoundException || e is NoSuchFileException) Rpc.STATUS_NOT_FOUND else Rpc.STATUS_INTERNAL
  }
  class PayloadTooLargeException : ProtocolException("bytes too long")    // DeviceCodec catches the type
  ```

### R-59 · Optimization · Low — `AeadSession` uses one monitor for both directions

- **Location:** `AeadSession.kt:71,89,128`.
- **What the code does today:** `sealParts(...) = synchronized(lock) {` and `open(...) = synchronized(lock) {` share one lock although the send and receive keys and counters are disjoint.
- **Why it's flawed:** decrypting an inbound 256 KiB upload chunk blocks sealing a PONG, a push or a video frame, and the reverse. Its share of the ping delay under transfer is unmeasured: compare `rtt_probe` ping p95 during a 1 GiB upload before and after. HANDOFF Task 14 plans one `Cipher` per direction and does not mention the lock.
- **Use this instead:** `sendLock` and `recvLock`; `close()` takes both in a fixed order.
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch)
  fun sealParts(...) = synchronized(sendLock) { ... }
  fun open(...) = synchronized(recvLock) { ... }
  override fun close() = synchronized(sendLock) { synchronized(recvLock) { /* zero both keys */ } }
  ```

### R-60 · Simplification · Low — `currentSessionIsLan` and `currentSessionRouteIsLan` are the same value

- **Location:** `CompanionService.kt:677-678,688-689,794-797,973-974,983-984`.
- **What the code does today:** all four write sites set both: `currentSessionIsLan = isLan` then `currentSessionRouteIsLan = isLan`. `isClientConnected` and `hasActiveSession()` read the same expression, one with the lock and one without.
- **Why it's flawed:** one flag is duplication every future write site must remember. Session and route are separate volatiles, so a lock-free reader can see a new session with the old route.
- **Use this instead:** one `AtomicReference<ActiveSession?>` holding `(session, isLan)`.
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch)
  private class ActiveSession(val session: CompanionSession, val isLan: Boolean)
  private val active = AtomicReference<ActiveSession?>(null)
  val isClientConnected get() = active.get()?.session?.authenticated == true
  val currentSessionRouteIsLan get() = active.get()?.isLan == true
  ```

### R-61 · Loophole · Low — A platform `stop()` is not tied to a stream id (plausible)

- **Location:** `WirelessMediaCoordinator.kt:165-172,238-249`; `WirelessCameraStreamer.kt:147-157`.
- **What the code does today:** `stopPlatform` calls `camera.stop()` with no argument after the coordinator lock is released; `stop()` posts `closeCamera(); ...; callbacks = null; ...; promote(false)`.
- **Why it's flawed:** when a session is replaced, a late `stop()` for the old stream can be posted after the new session's `start`, closing the new stream silently: the coordinator keeps it in `Starting` and the Mac never hears `Streaming` or `Stopped`. `promote(false)` is also unconditional, so every camera stop re-issues `startForeground`.
- **Use this instead:** pass the stream id to `stop` and ignore a stale one; demote only if promoted.
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch)
  override fun stop(streamId: Int) { handler.post {
      if (callbacks?.streamId != streamId) return@post
      closeCamera(); callbacks = null; config = null
      if (promoted) { promoted = false; promote(false) }
  } }
  ```

### R-62 · Loophole · Low — mDNS: a failed registration is never retried, and refresh re-registers before the old record is withdrawn (plausible)

- **Location:** `NsdAdvertiser.kt:38-51,66-69,78-86`.
- **What the code does today:** `onRegistrationFailed` only clears the listener; `refresh()` is `stop()` followed by `sync(...)`; `onServiceUnregistered` is `= Unit`.
- **Why it's flawed:** unregistering is asynchronous. Registering the same name immediately can collide with the record still being withdrawn, and after a failure nothing re-registers until the next rebind, so the phone can listen with no advert. Needs a check on the device.
- **Use this instead:** chain the re-register from `onServiceUnregistered`, and retry once after a failure.
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch)
  fun refresh(...) = synchronized(lock) {
      val old = activeListener ?: return sync(enabled, peerId, port)
      pending = Triple(enabled, peerId, port); stopLocked(manager)    // onServiceUnregistered -> sync(pending)
  }
  ```

### R-63 · Loophole · Low — Bridge `OPEN` connects to adbd on the session's only reader thread

- **Location:** `AdbBridgeSession.kt:106-113,132-157`; `CompanionService.kt:576-587`.
- **What the code does today:** `run()` → `onStream` → `open(id)` → `connect(port)`, a socket connect with a 2 s timeout, on the thread that reads the session socket.
- **Why it's flawed:** while it connects, PING goes unanswered and data and credit frames for the other streams stall for up to 2 s. It mirrors pass-1 F-14 on the phone side.
- **Use this instead:** register the stream first and connect on its pump thread; a failure sends `Close(ConnectFailed)` from there.
- **How to migrate (Before → After):**
  ```kotlin
  // Before
  val socket = try { connect(port) } catch (_: IOException) { return sendClose(id, ConnectFailed) }
  // After (sketch)
  val stream = BridgeStream(id); streams[id] = stream
  stream.start { connect(port) }      // pump thread dials; on IOException -> fail(ConnectFailed)
  ```

### R-64 · Loophole · Low — Share staging expires from creation time on the wall clock

- **Location:** `ShareStaging.kt:18,21,42-44,52-55,82-89`.
- **What the code does today:** `private class Entry(val files: List<StagedFile>, val createdMs: Long)` with `clock: () -> Long = System::currentTimeMillis`; the sweep runs only inside `register` and `read`.
- **Why it's flawed:** a `read` sweeps its own share once it is 30 minutes old, so a long multi-file download gets a 404 partway through. A wall-clock step forward expires every share and a step back makes them immortal. The recursive delete runs inside the monitor.
- **Use this instead:** a monotonic clock (`SystemClock::elapsedRealtime` passed in production), expiry from last access, deletion outside the monitor. This also gives pass-1 F-17's timer sweep the right clock.
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch)
  private class Entry(val files: List<StagedFile>, @Volatile var lastUsedMs: Long)
  val staged = synchronized(this) { entries[shareId]?.also { it.lastUsedMs = clock() }?.files?.getOrNull(index) }
  val expired = synchronized(this) { takeExpiredLocked() }; expired.forEach(::deleteDir)
  ```

### R-65 · Simplification · Low — Polling where a blocking wait already exists

- **Location:** `MediaSendQueue.kt:76-105,160-179`; `PairingProtocol.kt:603,641-651`.
- **What the code does today:** `val next = queue.take(200) ?: continue`; a 500 ms `soTimeout` on the pairing server socket with `catch (_: SocketTimeoutException) { continue }`; and `dropOneLocked` copies the deque (`val list = frames.toMutableList()` ... `frames.addAll(list)`).
- **Why it's flawed:** the media sender wakes five times a second for the whole stream, including a stream waiting for consent with no frames, although `close()` already signals the condition. The pairing server wakes twice a second for 120 s to re-check a deadline it could pass as the timeout. Wake-up cost unmeasured (`perf-baseline.sh android-service` thread ticks would show it).
- **Use this instead:** wait without a timeout and let `close()` wake it; set `soTimeout` to the time remaining; remove through an iterator.
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch)
  while (true) { val next = queue.take() ?: break; if (!runCatching { write(next) }.getOrDefault(false)) { queue.close(); break } }
  serverSocket.soTimeout = remaining.coerceIn(1, Int.MAX_VALUE.toLong()).toInt()
  ```

### R-66 · Loophole · Low — `CallTracker` is written under a lock and read without one

- **Location:** `TelemetryBridge.kt:119-138,167-180,244-248`.
- **What the code does today:** `var phase = CallPhase.Idle; private set` (also `isIncoming`, `sinceMs`) are plain fields; `update()` is `@Synchronized` on the main thread; `state()` reads all three unsynchronised on the RPC and push threads.
- **Why it's flawed:** there is no happens-before edge, so a reader may see a stale or mixed triple. `answer()` can then return 409 "no ringing call" for a call that is ringing.
- **Use this instead:** one immutable snapshot in a `@Volatile` field.
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch)
  data class Call(val phase: CallPhase, val isIncoming: Boolean, val sinceMs: Long)
  @Volatile var current = Call(CallPhase.Idle, false, 0); private set
  ```

### R-67 · Simplification · Low — Every post-auth frame header is parsed twice by two copies of the parser

- **Location:** `ProtocolCodec.kt:108-120,130-140`; `AeadSession.kt:108-125`.
- **What the code does today:** `readEncrypted` calls `readHead(input)` and then `session.openFrame(h.raw, payload)`, which re-wraps the same 12 bytes and repeats the magic, kind and length checks.
- **Why it's flawed:** two header decoders must be kept in step; a rule added to one (a new flag bit) is silently missing from the other. This is separate from the three wire reader copies in the pass-1 cut list.
- **Use this instead:** `readEncrypted` uses the parsed header and calls `session.open(h.raw, payload)` directly.
- **How to migrate (Before → After):**
  ```kotlin
  // Before
  return session.openFrame(h.raw, payload)
  // After (sketch)
  if (h.flags and AeadSession.FLAG_ENCRYPTED == 0) throw ProtocolException("post-auth frame is missing FLAG_ENCRYPTED")
  return Frame(h.kind, h.streamId, session.open(h.raw, payload), h.flags and AeadSession.FLAG_ENCRYPTED.inv())
  ```

---

## 5. Android UI (Compose and activities)

All 14 `ui/` files and the five activities were read by the review pass. Paths are under `android/app/src/main/java/com/conduit/companion/`. The cited lines of R-70 to R-80 were re-opened; R-81 to R-84 were not all re-opened.

Facts that apply to several items:

- The Compose compiler is 2.0.21, so strong skipping is on. No "unstable parameter" items are reported; the recomposition items are all state read during composition.
- `docs/perf/baseline-2026-12-05.md` records the Android frame statistics as invalid (screen asleep), so no UI performance number exists and every cost below is unmeasured.
- `androidx.lifecycle` (`collectAsStateWithLifecycle`, `LifecycleResumeEffect`, `by viewModels()`) is on the classpath transitively through Compose UI and `activity-compose`. Importing it directly should be backed by declaring `androidx.lifecycle:lifecycle-runtime-compose`; it is AndroidX and already in the APK, so it is within rule 10.

### R-70 · Loophole · High — A failed QR scan re-submits the same code in a loop

- **Location:** `QrPairActivity.kt:410-414,436-437,484-492`; Mac-side limit at `crates/conduit-protocol/src/pairing.rs:65`.
- **What the code does today:** a failure only clears the in-progress flag, and the next camera frame submits again:
  ```kotlin
  runOnUiThread {
      pairingInProgress = false
      submitting = false
      statusMessage = getString(R.string.qr_pair_failed, ...)
  ```
  ```kotlin
  if (pairingInProgress || pairedDone) return
  if (now - lastDecodeMs < DECODE_THROTTLE_MS) return      // 120 ms
  ```
- **Why it's flawed:** nothing remembers the code that just failed and there is no backoff. While the Mac's QR stays in frame, each failure is followed by a new attempt about 120 ms later. The Mac closes its pairing window after `PAIRING_MAX_FAILED_ATTEMPTS = 3`, so one stale QR can burn the whole window in under a second (the lockout timing is plausible, not run), and the status text flips too fast to read.
- **Use this instead:** remember the failed payload and refuse it until the camera sees a different code or the user taps "Try again".
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch)
  failedUri = rawUri                         // main-thread field, set in the failure branch
  // submitPairingUri():
  if (pairingInProgress || pairedDone || rawUri == failedUri) return
  // "Try again" pill and manual entry: failedUri = null
  ```

### R-71 · Loophole · High — Permission requests dead-end after a permanent denial

- **Location:** `MainActivity.kt:70-83,275`; `QrPairActivity.kt:218-220`.
- **What the code does today:** every path launches the system dialog and the callback only refreshes:
  ```kotlin
  private val requestCameraPermission =
      registerForActivityResult(ActivityResultContracts.RequestPermission()) { refresh() }
  ```
- **Why it's flawed:** on Android 11 and later a second denial is permanent, and `launch()` then returns `false` immediately with no dialog. The "Allow" buttons for Camera and for notifications, and the QR screen's "Allow camera" button, do nothing, and the Call awareness toggle snaps back to off with no hint. No path leads to App info. Rule 9 requires missing access to be reported. (The no-dialog behaviour needs a run on the device.)
- **Use this instead:** `ActivityCompat.shouldShowRequestPermissionRationale` (androidx.core, already declared) in each result callback; when the request was denied and no rationale is offered, open settings and say why.
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch)
  registerForActivityResult(RequestPermission()) { granted ->
      if (!granted && !ActivityCompat.shouldShowRequestPermissionRationale(this, Manifest.permission.CAMERA)) openAppInfo()
      refresh()
  }
  ```
  A first-time dismissal also reports no rationale, so record the value before `launch` and open settings only if it was false both before and after.

### R-72 · Replacement · High — Toggles, tabs and segments expose no state to accessibility

- **Location:** `ui/PixelComponents.kt:92-117,230-246,502`; `ui/FloatingNavPill.kt:93`.
- **What the code does today:** switches are a clickable row with a decorative switch drawn inside it:
  ```kotlin
  PixelGroupRow(position, onClick = { if (enabled) { ... onCheckedChange(!checked) } ... }) { ... PixelSwitch(checked, enabled = enabled) }
  ```
  The row uses `pixelClickable(... role: Role = Role.Button ...)`. Segments and nav items use `clickable(..., role = Role.Tab)`.
- **Why it's flawed:** a screen reader announces "Encrypted Wi-Fi & Hotspot", "Wireless scrcpy" (a security switch) and "Call awareness" as buttons with no on/off value. The selected segment is the disabled one, so it reads as "disabled", not "selected". Nav tabs never report selection. (Exact TalkBack wording not run.)
- **Use this instead:** `Modifier.toggleable`, `selectable` and `selectableGroup` from Compose foundation, plus `semantics { disabled() }`.
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch)
  Row(Modifier.toggleable(value = checked, role = Role.Switch) { if (enabled) onCheckedChange(it) else onDisabledClick?.invoke() }
          .semantics { if (!enabled) disabled() }) { ... }
  // segments: Row(Modifier.selectableGroup()) { Modifier.selectable(selected = active, role = Role.RadioButton) { onSelect(value) } }
  // nav:      Modifier.selectable(selected = active, role = Role.Tab, onClick = onClick)
  ```

### R-73 · Replacement · Medium — `pixelClickable` reads press state during composition

- **Location:** `ui/PixelComponents.kt:92-117,207`; the file's own rule at `:82-84`.
- **What the code does today:**
  ```kotlin
  @Composable
  fun Modifier.pixelClickable(...): Modifier {
      val interaction = remember { MutableInteractionSource() }
      val pressed by interaction.collectIsPressedAsState()
      val scale = animateFloatAsState(targetValue = if (pressed) pressedScale else 1f, ...)
  ```
- **Why it's flawed:** `pressed` is read in composition, so each press and release recomposes the enclosing restart scope (for the QR close button, the whole screen). Because it is not a standard indication it cannot be combined with `toggleable` or `selectable`, which is why R-72 exists and why three call sites hand-roll `clickable(indication = null, ...)`.
- **Use this instead:** one `IndicationNodeFactory` (Compose foundation 1.7+, present at the pinned 1.8.0) that scales in the draw phase, provided once through `LocalIndication`.
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch)
  data class PressScale(val to: Float = 0.97f) : IndicationNodeFactory {
      override fun create(src: InteractionSource): DelegatableNode = object : Modifier.Node(), DrawModifierNode {
          val s = Animatable(1f)
          override fun onAttach() { coroutineScope.launch { src.interactions.collectLatest {
              if (it is PressInteraction.Press) s.animateTo(to) else s.animateTo(1f) } } }
          override fun ContentDrawScope.draw() { scale(s.value) { this@draw.drawContent() } }
      }
  }
  // CompanionTheme: CompositionLocalProvider(LocalIndication provides PressScale()) { ... }
  ```

### R-74 · Loophole · Medium — Icons are private-use text; icon-only buttons, the countdown and hints are unlabelled

- **Location:** `ui/PixelType.kt:85-103`; `ui/QrPairScreen.kt:88-97,152-166`; `ui/PixelComponents.kt:441-453,541-562`.
- **What the code does today:** `BasicText(text = glyph.toString(), modifier = modifier, ...)` where the glyph is an icon-font code point. The QR close and torch buttons wrap such an icon with no label. The pairing countdown is one animated text node per character.
- **Why it's flawed:** every icon adds a text node holding a private-use character to the accessibility tree; close and torch have no accessible name; the countdown is four one-character nodes changing every second; the hint snackbar, which is the only feedback for a disabled tile, is never announced.
- **Use this instead:** `clearAndSetSemantics {}` on glyph icons, `contentDescription` on icon-only buttons, `liveRegion = LiveRegionMode.Polite` on the snackbar.
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch)
  BasicText(text = glyph.toString(), modifier = modifier.clearAndSetSemantics { }, ...)
  // close:     Modifier.semantics { contentDescription = "Close" }.clickable(role = Role.Button, onClick = ui::done)
  // countdown: Modifier.clearAndSetSemantics { contentDescription = "$remaining seconds left" }
  // snackbar:  Modifier.semantics { liveRegion = LiveRegionMode.Polite }
  ```

### R-75 · Replacement · Medium — No pushed state: timed re-reads, dropped refreshes, callbacks bound to a dead activity

- **Location:** `MainActivity.kt:138-151,180,198,206,222`; `PairingSessionManager.kt:71-115`.
- **What the code does today:**
  ```kotlin
  private fun refresh() {
      if (readPending) return
  ...
  handler.postDelayed({ refresh() }, 300)
  ...
  PairingSessionManager.startPairing(this) { handler.post { refresh() } }
  ```
- **Why it's flawed:** a refresh requested while a read is in flight is dropped, not queued, so a read that sampled before the user's action wins; the 300 and 400 ms delays are guesses that paper over it. The pairing callback captures the activity and is held by the process-wide pairing server for up to 120 s, so after a configuration change it updates a destroyed instance. All of this converges only because of the 1 s poller that HANDOFF 7.4 item 6 and Task 15 plan to remove; once it goes these become stuck-UI bugs.
- **Use this instead:** the owners publish state and the UI collects it. `MutableStateFlow` in the service companion and in `PairingSessionManager`, collected with `collectAsStateWithLifecycle()`; permission bits re-read in `LifecycleResumeEffect`. A no-declaration alternative already exists in the code: `MacThemeStore` (`ui/CompanionTheme.kt:43,58-61`) writes process-level snapshot state from the service thread.
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch)
  object CompanionLiveState { val service = MutableStateFlow(ServiceState()) }      // set where isRunning etc. are set today
  // MainActivity.setContent:
  val service by CompanionLiveState.service.collectAsStateWithLifecycle()
  val pairing by PairingSessionManager.snapshot.collectAsStateWithLifecycle()
  var perms by remember { mutableStateOf(Permissions.read(app)) }
  LifecycleResumeEffect(Unit) { perms = Permissions.read(app); onPauseOrDispose { } }
  CompanionApp(CompanionStatus.of(service, pairing, perms), ...)     // no ticker, no postDelayed
  ```
  This pairs with R-55 and R-60 (one listener state, one active-session value): those become the values the flow carries.

### R-76 · Loophole · Medium — Cold start shows a paired phone as "No Mac yet", and the status pill then opens the QR scanner

- **Location:** `MainActivity.kt:108,129`; `PairingSessionManager.kt:37-51`; `ui/CompanionApp.kt:206`.
- **What the code does today:** `status = CompanionStatus.read(this)` runs in `onCreate` on the main thread. The pairing cache it reads is filled only by `refreshAsync`, first called in `onResume`. The pill handler is `!status.paired -> actions.scanQr()`.
- **Why it's flawed:** in a fresh process the first frame renders "not paired" for a paired phone. A tap on the status pill in that window opens the QR scanner, which is the entry to the overwrite flow in pass-1 F-01. "Not loaded yet" is represented as "not paired"; the flag that would distinguish them, `cachedLoaded`, is write-only (pass-1 cut list). (Visible duration not measured.)
- **Use this instead:** make pairing tri-state and render nothing actionable until it is loaded; the activity already tolerates `status == null`.
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch)
  // PairingSessionManager.Snapshot gains `val loaded: Boolean` (= cachedLoaded)
  // onCreate: no synchronous read
  // refresh(): if (next != null && next.pairingLoaded && next != status) status = next
  ```

### R-77 · Simplification · Medium — `QrPairActivity` keeps each fact twice; one pair already disagrees

- **Location:** `QrPairActivity.kt:75,96,386-387,394-395,478`.
- **What the code does today:** four facts are each held as a plain field and a Compose field, synchronised by hand: `torchEnabled`/`torchOn`, `hasFlash`/`showTorch`, `pairingInProgress`/`submitting`, `pairedDone`/`pairedSas`.
  ```kotlin
  private fun closeCamera() {
      torchEnabled = false          // torchOn is not touched
  ```
- **Why it's flawed:** after pause and resume with the torch on, the button still draws "on" while the LED is off, and the next tap turns the LED on with no visible change. The activity declares no `configChanges`, so a dark-mode or font-scale change recreates it and the new instance shows the scanner again even if the key was already saved, so the security code is never shown (recreation triggers not run). Eight independent state fields allow impossible combinations.
- **Use this instead:** one immutable state object in a `ViewModel` (`by viewModels()`, available through `activity-compose`). The camera objects stay in the activity.
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch)
  sealed interface QrPhase { data object Scanning; data object Submitting; data class Failed(val msg: String); data class Paired(val name: String, val sas: String) }
  data class QrPairState(val phase: QrPhase = QrPhase.Scanning, val hasFlash: Boolean = false, val torchOn: Boolean = false)
  class QrPairViewModel : ViewModel() { var state by mutableStateOf(QrPairState()) }   // pair() runs here and outlives recreation
  // closeCamera(): vm.state = vm.state.copy(torchOn = false)
  ```
  `QrPhase.Failed` also gives R-70 its place to remember the failed code, and a `Paired` phase that survives recreation is what a "codes match" gate (pass-1 F-01) needs.

### R-78 · Optimization · Medium — Theme cross-fade recomposes the whole app every frame and is coupled by list index

- **Location:** `ui/CompanionTheme.kt:141-155`; `ui/PixelPalette.kt:218`.
- **What the code does today:**
  ```kotlin
  val r = target.roles().map { a(it) }
  return PixelPalette(
      isDark = target.isDark,
      surface = r[0].value, surfaceContainerLowest = r[1].value, surfaceContainerLow = r[2].value,
  ```
  The result feeds a `staticCompositionLocalOf`.
- **Why it's flawed:** twenty colour springs are read in composition and fed to a static composition local, so every frame of a theme change invalidates everything under the provider and allocates a new palette. A theme change is also triggered by the Mac, not only by the user. Adding a colour role means editing three lists in the same order with no compiler check. Cost unmeasured (`perf-baseline.sh android` frame stats while switching theme, screen on).
- **Use this instead:** snap the palette and fade one full-screen scrim in the draw phase.
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch)
  CompositionLocalProvider(LocalPixelPalette provides resolved.palette) {
      val veil = remember { Animatable(0f) }; var prev by remember { mutableStateOf(resolved.palette.surface) }
      LaunchedEffect(resolved.palette) { veil.snapTo(1f); veil.animateTo(0f); prev = resolved.palette.surface }
      Box(Modifier.drawWithContent { drawContent(); if (veil.value > 0f) drawRect(prev.copy(alpha = veil.value)) }) { content(resolved) }
  }
  ```

### R-79 · Simplification · Medium — Access items are addressed by string literals with a throwing lookup in composition

- **Location:** `ui/CompanionStatus.kt:63,87-122`; `MainActivity.kt:269-278`; `ui/SettingsScreen.kt:112`.
- **What the code does today:** `fun access(id: String) = access.first { it.id == id }` and `when (id) { "notifications" -> ... "input" -> ... }` with no `else`.
- **Why it's flawed:** six ids are repeated across five files. A typo at a read site throws `NoSuchElementException` during composition, which crashes the app; a typo in the `when` is a silent no-op.
- **Use this instead:** an `enum class AccessId` with an exhaustive `when`.
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch)
  enum class AccessId { Notifications, Files, Post, Battery, Camera, Input }
  override fun openAccess(id: AccessId) = when (id) { AccessId.Notifications -> openNotificationAccess(); ... }   // exhaustive
  ```

### R-80 · Simplification · Low — Home-grown "reduce motion" duplicates the platform's and is wired into one activity only

- **Location:** `ui/PixelMotion.kt:39-53,85-90`; `MainActivity.kt:52,117,126-127`.
- **What the code does today:** `var reduceMotion: Boolean = false` is a process-global read while building animation specs: `spring(if (reduceMotion) Spring.DampingRatioNoBouncy else ratio, stiffness)`. Only `MainActivity.onResume` sets it.
- **Why it's flawed:** `QrPairActivity` neither sets the global nor provides the composition local, so its scan-frame animation never honours the setting. Compose already applies the system animator scale to its animations (behaviour at scale 0 needs a device check), which makes the global redundant where it is wired and absent where it is not.
- **Use this instead:** delete the global, `LocalReduceMotion` and the two helpers; rely on the platform scale.
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch)
  private fun <T> spatial(stiffness: Float, ratio: Float) = spring<T>(ratio, stiffness)
  ```

### R-81 · Optimization · Low — Root `BoxWithConstraints` subcomposes the whole app for one boolean

- **Location:** `ui/CompanionApp.kt:144-146`; `ui/PixelComponents.kt:474-484`.
- **What the code does today:** `BoxWithConstraints(Modifier.fillMaxSize().background(p.surface)) { val roomy = maxWidth >= 460.dp`.
- **Why it's flawed:** `BoxWithConstraints` is a subcompose layout, so all four screens are composed inside the layout pass only to decide whether the status pill shows a label. Cost unmeasured.
- **Use this instead:** `LocalConfiguration.current.screenWidthDp` at the root; `Modifier.weight(1f)` in the segmented control.
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch)
  val roomy = LocalConfiguration.current.screenWidthDp >= 460
  Box(Modifier.fillMaxSize().background(p.surface)) { ... }
  ```

### R-82 · Simplification · Low — Dead branches that advertise behaviour that never runs

- **Location:** `ui/PixelComponents.kt:326-356`; `QrPairActivity.kt:482`; `MainActivity.kt:60`.
- **What the code does today:** `fun PixelSwitch(checked: Boolean, onCheckedChange: ((Boolean) -> Unit)? = null, enabled: Boolean = true)` has one caller, which never passes `onCheckedChange`. `setResult(RESULT_OK)` is set for an activity started with plain `startActivity`. `readPending` is `@Volatile` but only touched on the main thread.
- **Why it's flawed:** the switch's press source is attached only in the never-taken branch, so the documented "stretches while pressed" cannot happen. The annotation misleads readers about threading.
- **Use this instead:** delete the parameter and branch; pass the row's interaction source if the stretch is wanted.
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch)
  fun PixelSwitch(checked: Boolean, enabled: Boolean = true, interaction: InteractionSource? = null) {
      val pressed = interaction?.collectIsPressedAsState()?.value == true
  ```

### R-83 · Simplification · Low — Protocol constants and UI blocks retyped as literals

- **Location:** port at `ui/HomeScreen.kt:65`, `ui/ConnectScreen.kt:192,196`; pairing limits at `ui/ConnectScreen.kt:295-296`; duplicated security-code boxes at `ui/ConnectScreen.kt:278-291` and `ui/QrPairScreen.kt:265-278`.
- **What the code does today:** `"On · port 27777"`, `"Pairing closed after 3 failed attempts."`, `"Pairing window expired after 120 seconds."`.
- **Why it's flawed:** changing the port, the time limit or the attempt limit leaves the UI stating the old value with no compile error. The two security-code renderers have already drifted in size and spacing.
- **Use this instead:** interpolate the constants; one `SasCode` composable.
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch)
  PairingServerState.FailedLocked -> stringResource(R.string.pairing_locked, PairingProtocol.MAX_FAILED_ATTEMPTS)
  "On · port ${CompanionService.PORT}"
  ```

### R-84 · Loophole · Low — Restricted Settings help appears only for notification access

- **Location:** `ui/AccessScreen.kt:35-47`; `MainActivity.kt:276`.
- **What the code does today:** `if (!notifications.granted && Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {` gates the help card.
- **Why it's flawed:** Restricted Settings also blocks accessibility services for sideloaded apps. When notification access is granted but Conduit Input is not, the help card is gone and the user is sent to a greyed-out switch. Rule 9 asks for this guidance. (That the toggle is restricted on this OEM build needs a device check.)
- **Use this instead:** show the card when either restricted grant is missing.
- **How to migrate (Before → After):**
  ```kotlin
  // After (sketch)
  val restrictedMissing = !notifications.granted || !status.access(AccessId.Input).granted
  if (restrictedMissing && SDK_INT >= TIRAMISU) { ... }
  ```

---

## 6. Layer-by-layer cheat sheet: stop doing X, do Y instead

### Rust

| Stop | Do instead | Items |
|---|---|---|
| Hand-writing `subscribe_state` + `subscribe_push` + `select!` in every feed | Implement `SessionFeed`; one runner owns edge detection, lag and deadlines | R-10 |
| Awaiting an RPC with no deadline; dropping `JoinHandle`s | `tokio::time::timeout` per call; an abort-on-drop guard around spawned work | R-11, R-12 |
| Publishing one fact through several `watch` channels | One `watch<SessionSnapshot>` replaced atomically | R-02 |
| `lock().ok()` and `if let Ok(..) = lock()` | One `lock()` helper that recovers with `into_inner()` | R-23 |
| `e.to_string()` inside error enums | Carry `ProtocolError`, `TransportError` and `io::ErrorKind` | R-18 |
| Raw `extend_from_slice` writes paired with a strict `finish()` | `Writer` + `Wire` trait; lenient tails; length-prefixed list elements | R-16, R-17 |
| Sending owned payloads through `broadcast`; cloning cached listings | `Arc<Push>`, `Arc<[FileEntry]>` | R-19, R-20 |
| `pop_timeout(200 ms)` to poll a stop flag | Block on the condition variable; `close()` wakes it | R-26 |
| Boolean parameters for behaviour | Two-variant enums (`IfExists`, `Depth`) | R-27 |

### Swift (macOS 13, no `@Observable`)

| Stop | Do instead | Items |
|---|---|---|
| `Task { @MainActor in }` per FFI callback, and eleven hand-written bridge classes | One `AsyncStream`-backed bridge with a single main-actor consumer | R-03 |
| One untyped `onChange` fanned out to `connectionChanged(active:)` | Typed `onSessionStarted` / `onSessionEnded` / `onDisplayChanged` | R-04 |
| Handing the Rust client to every store with no way back | One owner, `detach()` on every store, explicit `shutdown()` | R-01 |
| Computed properties that call the system or the FFI | Stored properties assigned where the inputs change | R-05 |
| `Task { await previous?.value ... }` chains | One cancellable `SerialTaskQueue`, session token checked per job | R-32 |
| Returning `[]`, `nil` or a discarded `Bool` from phone parsers and restores | Throwing parsers and typed outcomes that are published | R-30, R-31, R-41 |
| Phone-side state held in several in-memory flags | One actor that journals it and is the only reader | R-33, R-46 |
| Trusting state computed once (layout plan, hotspot from route) | Recompute on screen, sleep/wake and route events | R-06, R-34, R-35 |
| Loading in `onAppear` | Load on model events keyed by session epoch and path | R-43 |
| Owner-hides-panel toast dismissal, four copies | One `ConduitToastPanel` base that dismisses itself | R-39 |

### Kotlin

| Stop | Do instead | Items |
|---|---|---|
| Treating "detach the current session" as revocation | An admission epoch bumped under the session lock and re-checked at install | R-50 |
| A lock created inside a class that is instantiated per call | A process-wide lock or one shared instance | R-51 |
| Holding a lock across socket, disk, Keystore or Binder calls | Decide under the lock, do I/O outside it, publish an immutable snapshot | R-52, R-57 |
| Several `@Volatile` booleans or parallel statics for one state | One sealed or immutable value in a single `AtomicReference` | R-55, R-60, R-66 |
| Branching on `e.message` | Typed exceptions and errno values | R-58 |
| Timed polling (`take(200)`, `soTimeout = 500`) | Blocking waits that `close()` wakes | R-65 |
| `Handler.postDelayed(refresh, 300)` and a 1 s poller | Owners publish state (`StateFlow` or snapshot state); UI collects it | R-75 |
| One fact in two activity fields | One immutable UI-state object in a `ViewModel` | R-77 |
| `clickable(role = Button)` plus a decorative switch | `toggleable`, `selectable`, `selectableGroup`, with real semantics | R-72, R-74 |
| Reading press or animation state in composition | Read it in the draw phase (`IndicationNodeFactory`, `drawWithContent`) | R-73, R-78 |
| Launching a permission request and only refreshing | Check the rationale flag in the callback and route to settings | R-71 |
| Coroutines in service code | Not recommended here: it needs an undeclared non-AndroidX artifact and does not make blocking sockets cancellable | section 4 note |

### FFI and protocol

| Stop | Do instead | Items |
|---|---|---|
| Getters polled after a callback (`peerInfo()`, `sessionEpoch()`, `connectionProblem()`) | Deliver the whole snapshot in the callback | R-02 |
| Relying on `Drop` across the FFI for teardown | An explicit, idempotent `shutdown()` that `Drop` also calls | R-01 |
| Strict tail checks on every message | Lenient tails on top-level messages; strict only for auth, pairing and stream frames | R-16 |
| Two header parsers, two package grammars, four hex encoders | One of each, exported from the protocol layer | R-29, R-67 |
| Error text as the cross-layer contract | Typed status from phone errno to Mac message | R-18, R-58 |

---

## 7. Dependency and bloat replacement table

Numbers come from `docs/perf/baseline-2026-12-05.md`, the local optimized APK and its R8 `mapping.txt`, and `cargo tree`. "Unmeasured" means no number exists yet; the last column names what would produce one.

| Current dependency or pattern | Leaner replacement | Saving and trade-off |
|---|---|---|
| `uniffi` with default features (`cargo-metadata`) in the shipped library | `default-features = false, features = ["tokio", "macro-scaffolding"]`; a `bindgen` feature for the tool (R-22) | Removes `cargo_metadata`, `semver`, `serde`, `serde_json`, `camino` and helpers from the library's dependency graph. Size unmeasured (`nm --size-sort -S` on the static library). No trade-off for the library |
| `p256` default features | `default-features = false, features = ["ecdh"]` (R-24) | Drops eight crates (`ecdsa`, `der`, `pkcs8`, `spki`, ...). Size unmeasured. Needs one `cargo check` |
| `p256` itself | Keep | `ring` and `aws-lc` break rule 10; x25519 breaks the v3 wire format |
| `thiserror` in `conduit-webdav` | Remove (already in the pass-1 cut list) | One manifest line |
| `serde`, `bincode` or `prost` for codecs | Do not add; in-repo `Writer` + `Wire` (R-17) | No new dependency; byte layout stays shared with Kotlin |
| `tokio-util`, `bytes`, `hex`, `base64`, `httpdate` | Do not add | None of the items above needs them |
| `resources.arsc` at 1.10 MB, 22% of the 4.8 MiB APK, while the app ships English strings only | `androidResources { localeFilters += "en" }` (or `resourceConfigurations`) in `android/app/build.gradle.kts`, alongside the `isShrinkResources` already planned in HANDOFF Task 16 | Removes the AppCompat and Material translations for other locales. Saving unmeasured: compare `resources.arsc` in the APK listing before and after. Trade-off: system-provided strings inside those libraries stay English on other locales |
| `appcompat` (217 classes kept after R8) and `material` (203 kept) | Keep | Removal is rejected in HANDOFF 10.8 |
| `kotlinx-coroutines` (236 classes kept, transitive through Compose) | Leave as is; do not declare it for service code | Already paid for by Compose; declaring it is outside rule 10 and buys nothing for blocking sockets |
| `androidx.lifecycle` used only transitively | Declare `lifecycle-runtime-compose` if R-75 is adopted | Zero APK bytes (already present through Compose UI); AndroidX, within rule 10 |
| `zxing-core` (103 classes kept) | Keep | Already minimal after R8; no platform QR decoder without Play Services |
| Twenty colour springs per theme change | One scrim `Animatable` (R-78) | Removes 19 animations and the per-frame palette allocation. Unmeasured |
| Four toast panels, four `Task` chains, six feed loops, eleven bridge classes | One base panel (R-39), one serial queue (R-32), one feed runner (R-10), one stream bridge (R-03) | About 120 + 150 + 60 lines by the review passes' estimates, and four classes of bug fixed in one place each |
| Per-push deep clone ×7; per-request listing clone | `Arc<Push>`, `Arc<[FileEntry]>` (R-19, R-20) | Up to 448 KiB copied per screenshot push today (derived from the 64 KiB cap × 7 receivers). Allocation counts unmeasured |

---

## 8. Top 10 refactors by impact-to-effort

Effort is a rough size: **S** under a day, **M** one to three days, **L** about a week. Impact is what stops happening.

| # | Refactor | Items | Effort | What it buys |
|---|---|---|---|---|
| 1 | Add `guard active != connected` to `ClipboardController.connectionChanged` (and gate `loadStorageSummary`) | R-04 (immediate fix) | S | Stops Clipboard Auto-Sync silently dropping copies; stops a phone RPC every 15 s |
| 2 | Admission epoch for phone sessions, process-wide key-store lock | R-50, R-51 | S | Unpair and Pause also revoke a handshake in flight; no half-written or undecryptable key file |
| 3 | RPC deadline in `TransportHandle::call`; abort-on-drop for spawned work | R-11, R-12 | S | No call can hang forever; cancelled transfers stop and release the busy guard |
| 4 | Throwing task-snapshot parser; publish failed settings restores | R-30, R-31 | S | PC Mode no longer hides every window on a bad poll; the user is told when the phone's settings were not put back |
| 5 | `detach()` + explicit `shutdown()` for the Rust client | R-01 | S | Unpair releases the runtime, the `adb` child and the key in memory |
| 6 | QR failed-code memory; permission dead-end routing | R-70, R-71 | S | Pairing window no longer burns out in under a second; "Allow" buttons always lead somewhere |
| 7 | One `SessionSnapshot` across Rust, FFI and Swift, with typed session events | R-02, R-03, R-04, R-05 | M | Removes the peer-info race, the epoch bookkeeping, five FFI getters, eleven bridge classes and the per-render system calls |
| 8 | One `SessionFeed` runner | R-10 (with R-11) | M | One session-edge rule and one lag policy for six feeds; about 150 lines removed |
| 9 | Accessibility semantics for the Compose design system | R-72, R-73, R-74 | M | Switches, tabs and icon buttons become usable with a screen reader; press feedback moves to the draw phase |
| 10 | Lenient decoder tails and the `Writer`/`Wire` trait | R-16, R-17 | L | Phone and Mac can be updated independently without silently losing features; codec boilerplate halves |

Items 1 to 6 are independent and small. Items 7 and 8 share the snapshot type and are best done together. Item 10 should precede any protocol addition.
