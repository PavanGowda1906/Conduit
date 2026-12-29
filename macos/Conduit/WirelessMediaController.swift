import AppKit
import os
import ConduitHelpers
import CoreImage

/// Zero-adb wireless Phone Camera and Screen Mirroring (Slice 7.6).
///
/// Video comes from the phone's hardware H.264 encoder as Media frames sealed inside the existing
/// Protocol v3 ChaCha20-Poly1305 session, is decoded by `VideoToolboxDecoder` and shown in
/// `WirelessVideoWindowController`. Frames go straight from the Rust pump thread to the decoder
/// queue; only stream state and decoded pictures touch the main actor.
@MainActor
final class WirelessMediaController: ObservableObject {
    enum Phase: Equatable {
        case idle
        case starting
        case awaitingConsent
        case streaming
    }

    enum Orientation: Equatable, CaseIterable {
        case auto, deg0, deg90, deg180, deg270

        var lock: UInt16? {
            switch self {
            case .auto: return nil
            case .deg0: return 0
            case .deg90: return 90
            case .deg180: return 180
            case .deg270: return 270
            }
        }

        var label: String {
            switch self {
            case .auto: return "Auto"
            case .deg0: return "0°"
            case .deg90: return "90°"
            case .deg180: return "180°"
            case .deg270: return "270°"
            }
        }
    }

    @Published private(set) var phase: Phase = .idle
    @Published private(set) var kind: WirelessStreamKind?
    @Published private(set) var statusLine: String?
    @Published private(set) var inputAvailable = false
    /// Mirror: the phone shows its lock screen, which Android hides from capture (black).
    @Published private(set) var phoneLocked = false
    @Published private(set) var torchAvailable = false
    @Published private(set) var maxZoom: Double = 1
    @Published private(set) var lens: WirelessLens = .back
    @Published private(set) var videoGeometry: VideoGeometry?
    @Published private(set) var framesPerSecond = 0
    @Published var zoom: Double = 1 { didSet { if zoom != oldValue { scheduleUpdate() } } }
    @Published var torch = false { didSet { if torch != oldValue { scheduleUpdate() } } }
    @Published var orientation: Orientation = .auto { didSet { if orientation != oldValue { scheduleUpdate() } } }

    var onChange: (() -> Void)?
    /// The phone has a front and a back camera (`CameraController`).
    var hasBothLenses: () -> Bool = { true }
    /// ⌘V with a picture or file on the clipboard (`HandOverController`).
    var onHandOver: ((HandOverSource) -> Void)?

    private let clipboard: ClipboardController
    private let decoder = VideoToolboxDecoder()
    private var client: ConduitClient?
    private var subscription: FfiSubscription?
    /// Decoded pictures to the main actor, newest two kept (R-03): a stalled main thread drops
    /// old pictures instead of queueing them. Lives as long as the decoder.
    private let pictures = FfiStream<DecodedPicture>(bufferingPolicy: .bufferingNewest(2))
    private var pictureConsumer: Task<Void, Never>?
    private var connected = false
    /// The phone replays live pointer input (`CAP_LIVE_INPUT`); otherwise taps and swipes.
    private(set) var liveInput = false
    /// The phone types into its focused text field (`CAP_KEYBOARD`).
    private(set) var liveKeyboard = false
    /// Live input waiting to be sent, in order (one call in flight at a time).
    private var inputs = PhoneInputQueue()
    private var inputPump: Task<Void, Never>?
    /// Bumped per pump and on reset, so a cancelled pump that finishes late never clears a newer one.
    private var inputPumpGeneration: UInt64 = 0
    private var streamId: UInt32?
    private var pendingKind: WirelessStreamKind?
    /// One token per `begin()`: replies to an older start are stale (F-24).
    private var startGate = StreamStartGate()
    private var window: WirelessVideoWindowController?
    private var lastPicture: DecodedPicture?
    private var updateTask: Task<Void, Never>?
    private var lastKeyframeRequest = Date.distantPast
    private var framesThisSecond = 0
    /// Smoothness numbers for the stream, logged every `statsEverySeconds` (numbers only).
    private let stats = StreamStatsRecorder()
    private var statsTicks = 0
    private static let statsEverySeconds = 10
    nonisolated private static let statsLog = Logger(subsystem: "com.conduit.mac", category: "mirror-stats")
    private var fpsTimer: Timer?

    /// Camera stream defaults: 1280 long edge, 30 fps, 6 Mbit/s. Mirror: 1600, 60 fps, 8 Mbit/s.
    private static let cameraMaxEdge: UInt16 = 1280
    private static let cameraBitrate: UInt32 = 6_000_000
    private static let mirrorMaxEdge: UInt16 = 1600
    private static let mirrorBitrate: UInt32 = 8_000_000

    init(clipboard: ClipboardController) {
        self.clipboard = clipboard
        let pictures = self.pictures
        decoder.onPicture = { picture in pictures.yield(picture) }
        pictureConsumer = pictures.consume { [weak self] picture in self?.show(picture) }
        decoder.onNeedKeyframe = { [weak self] id in
            DispatchQueue.main.async {
                MainActor.assumeIsolated { self?.requestKeyframe(id) }
            }
        }
    }


    func isActive(_ k: WirelessStreamKind) -> Bool { phase != .idle && kind == k }

    func attach(_ client: ConduitClient) {
        subscription?.cancel()
        self.client = client
        // Frames go straight to the decoder queue; stream state through one ordered stream.
        let decoder = self.decoder
        subscription = FfiSubscription(
            FfiStream<WirelessStreamState>(),
            subscribe: { [stats] in
                client.subscribeVideoFrames(listener: VideoFrameSink(decoder: decoder, states: $0, stats: stats)).cancel
            },
            handle: { [weak self] state in self?.received(state) }
        )
    }

    func connectionChanged(active: Bool) {
        guard active != connected else { return }
        connected = active
        if !active && phase != .idle {
            endLocally(message: "Phone disconnected")
        }
        onChange?()
    }

    /// The client was shut down (R-01): end any stream locally and let go of the client.
    func detach() {
        if phase != .idle { endLocally(message: "Phone disconnected") }
        updateTask?.cancel()
        updateTask = nil
        subscription?.cancel()
        subscription = nil
        client = nil
    }

    func shutdown() {
        if phase != .idle { stop() }
        subscription?.cancel()
        subscription = nil
        client = nil
        window?.close()
        window = nil
    }

    // MARK: Start / stop

    func toggleCamera() {
        if isActive(.camera) { stop() } else { startCamera() }
    }

    func toggleMirror() {
        if isActive(.mirror) { stop() } else { startMirror() }
    }

    /// `torch` (when given) is applied after any running stream is stopped, which resets it.
    func startCamera(torch: Bool? = nil) {
        guard let client, connected else { return setStatus("Connect your phone first") }
        let token = begin(.camera)
        if let torch { self.torch = torch }
        let config = WirelessCameraConfig(
            lens: lens, maxEdge: Self.cameraMaxEdge, fps: 30, bitrateBps: Self.cameraBitrate,
            zoom: Float(zoom), torch: self.torch && lens == .back, rotationLock: orientation.lock
        )
        Task { [weak self] in
            do {
                let info = try await client.startWirelessCamera(config: config)
                self?.started(info, kind: .camera, token: token)
            } catch {
                self?.failed(error, token: token)
            }
        }
    }

    func startMirror() {
        guard let client, connected else { return setStatus("Connect your phone first") }
        let token = begin(.mirror)
        liveInput = client.peerSupportsLiveInput()
        liveKeyboard = liveInput && client.peerSupportsKeyboard()
        let config = WirelessMirrorConfig(maxEdge: Self.mirrorMaxEdge, fps: 60, bitrateBps: Self.mirrorBitrate)
        Task { [weak self] in
            do {
                let info = try await client.startWirelessMirror(config: config)
                self?.started(info, kind: .mirror, token: token)
            } catch {
                self?.failed(error, token: token)
            }
        }
    }

    func stop() {
        if let k = kind ?? pendingKind { sendStop(k) }
        endLocally(message: nil)
        window?.close()
        window = nil
    }

    /// The user closed the viewer window.
    func viewerClosed() {
        window = nil
        if phase != .idle { stop() }
    }

    /// Asks the phone to stop a stream of kind `k` (fire and forget).
    private func sendStop(_ k: WirelessStreamKind) {
        guard let client, connected else { return }
        Task.detached(priority: .userInitiated) {
            switch k {
            case .camera: try? await client.stopWirelessCamera()
            case .mirror: try? await client.stopWirelessMirror()
            }
        }
    }

    /// A stream the Mac no longer wants is running on the phone (a late start reply, or a state
    /// push while idle): stop it unless the wanted stream is of the same kind (F-24).
    private func stopIfUnwanted(kind k: WirelessStreamKind, phaseIsStopped: Bool) {
        let action = UnwantedStreamPolicy.action(
            kind: k,
            phaseIsStopped: phaseIsStopped,
            controllerIdle: phase == .idle,
            currentKind: phase == .idle ? nil : (kind ?? pendingKind)
        )
        if action == .stop { sendStop(k) }
    }

    private func begin(_ k: WirelessStreamKind) -> UInt64 {
        if phase != .idle { stop() }
        let token = startGate.begin()
        pendingKind = k
        kind = k
        streamId = nil
        phase = .starting
        statusLine = "Connecting…"
        videoGeometry = nil
        lastPicture = nil
        decoder.reset()
        openWindow(for: k)
        startFpsTimer()
        onChange?()
        return token
    }

    private func started(_ info: WirelessStreamInfo, kind k: WirelessStreamKind, token: UInt64) {
        guard startGate.settle(token), phase != .idle else {
            // Stale: an older start, or one the user already stopped. Don't orphan it on the phone.
            stopIfUnwanted(kind: k, phaseIsStopped: info.phase == .stopped)
            return
        }
        streamId = info.streamId
        apply(phase: info.phase)
    }

    private func failed(_ error: Error, token: UInt64) {
        // A late failure of an older start must not reset the newer stream (F-24).
        guard startGate.settle(token) else { return }
        let message = Self.message(for: error)
        endLocally(message: message)
        window?.showEnded(message)
    }

    private func endLocally(message: String?) {
        phase = .idle
        phoneLocked = false
        pendingKind = nil
        resetLiveInput()
        startGate.end()
        // Per stream, like the scrcpy camera's: a later start never lights the LED unasked.
        torch = false
        streamId = nil
        decoder.reset()
        fpsTimer?.invalidate()
        fpsTimer = nil
        framesPerSecond = 0
        statusLine = message
        if let message { window?.showEnded(message) }
        onChange?()
    }

    // MARK: Phone state

    private func received(_ s: WirelessStreamState) {
        // Accept the state for our stream, or the first push of the stream we just asked for
        // (it can arrive before the RPC reply).
        if let id = streamId {
            guard s.streamId == id else {
                stopIfUnwanted(kind: s.kind, phaseIsStopped: s.phase == .stopped)
                return
            }
        } else {
            guard let p = pendingKind, p == s.kind, phase != .idle else {
                // A stream state while idle (or for another kind): the phone runs something the
                // Mac doesn't show. Stop it instead of leaving it capturing.
                stopIfUnwanted(kind: s.kind, phaseIsStopped: s.phase == .stopped)
                return
            }
            streamId = s.streamId
        }
        inputAvailable = s.inputAvailable
        phoneLocked = s.kind == .mirror && s.phoneLocked
        torchAvailable = s.torchAvailable
        maxZoom = max(1, Double(s.maxZoom))
        if zoom > maxZoom { zoom = maxZoom }
        if s.kind == .camera { lens = s.lens }
        if s.phase == .stopped {
            let message = Self.message(for: s.reason)
            endLocally(message: message)
            if s.reason == .stoppedByMac {
                window?.close()
                window = nil
            }
            return
        }
        apply(phase: s.phase)
    }

    private func apply(phase p: WirelessStreamPhase) {
        switch p {
        case .starting:
            phase = .starting
            statusLine = "Starting on phone…"
        case .awaitingConsent:
            phase = .awaitingConsent
            statusLine = kind == .mirror
                ? "Allow screen sharing on your phone to start mirroring"
                : "Tap the Conduit notification on your phone to start the camera"
        case .streaming:
            phase = .streaming
            statusLine = nil
        case .stopped:
            endLocally(message: nil)
        }
        window?.refresh()
        onChange?()
    }

    // MARK: Pictures

    private func show(_ picture: DecodedPicture) {
        guard phase != .idle else { return }
        lastPicture = picture
        framesThisSecond += 1
        let geometry = VideoGeometry(videoWidth: Double(picture.width), videoHeight: Double(picture.height), rotation: picture.rotation)
        if geometry != videoGeometry {
            videoGeometry = geometry
            window?.geometryChanged(geometry)
        }
        if phase != .streaming {
            phase = .streaming
            statusLine = nil
            window?.refresh()
        }
        window?.display(picture)
    }

    private func requestKeyframe(_ id: UInt32) {
        guard let client, id == streamId, Date().timeIntervalSince(lastKeyframeRequest) > 0.5 else { return }
        lastKeyframeRequest = Date()
        Task.detached(priority: .userInitiated) { try? await client.requestWirelessKeyframe(streamId: id) }
    }

    private func startFpsTimer() {
        fpsTimer?.invalidate()
        framesThisSecond = 0
        statsTicks = 0
        stats.reset()
        measureClockOffset()
        fpsTimer = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self else { return }
                self.framesPerSecond = self.framesThisSecond
                self.framesThisSecond = 0
                self.statsTicks += 1
                if self.statsTicks % Self.statsEverySeconds == 0 { self.logStats() }
            }
        }
    }

    /// Clock offset for absolute latency (plan Phase 2.1): seven `media.clock` round trips, the
    /// lowest-RTT one wins. An older phone answers 404 and the stats keep only relative lateness.
    private func measureClockOffset() {
        // Mirror only: camera frames may be stamped on another clock (BOOTTIME on some phones).
        guard kind == .mirror, let client else { return }
        let stats = self.stats
        Task.detached(priority: .utility) {
            var samples: [ClockOffset.Sample] = []
            for _ in 0..<7 {
                let send = ProcessInfo.processInfo.systemUptime * 1_000_000
                guard let phone = try? await client.phoneMediaClockUs() else { return }
                let recv = ProcessInfo.processInfo.systemUptime * 1_000_000
                samples.append(.init(macSendUs: send, phoneUs: Double(phone), macRecvUs: recv))
                try? await Task.sleep(for: .milliseconds(50))
            }
            guard let best = ClockOffset.best(samples) else { return }
            stats.setPhoneClockOffset(us: best.offsetUs)
            Self.statsLog.info("clock offset measured (error ±\(Int(best.errorUs / 1000), privacy: .public) ms)")
        }
    }

    /// One line per window: received fps and bitrate, lateness against the stream's best delay
    /// (p50/p95), capture-to-arrival latency once the clock offset is known, the longest gap and
    /// stalls over 200 ms, and pictures shown per second.
    private func logStats() {
        guard let s = stats.takeSummary() else { return }
        let kind = self.kind == .camera ? "camera" : "mirror"
        var line = String(
            format: "%@ fps %.1f kbps %.0f late p50 %.1f ms p95 %.1f ms max gap %.0f ms stalls %d shown %d/s",
            kind, s.fps, s.kbps, s.lateP50Ms, s.lateP95Ms, s.maxGapMs, s.stalls, framesPerSecond
        )
        if let p50 = s.latencyP50Ms, let p95 = s.latencyP95Ms {
            line += String(format: " latency p50 %.1f ms p95 %.1f ms", p50, p95)
        }
        Self.statsLog.info("\(line, privacy: .public)")
    }

    // MARK: Camera controls

    func flipLens() {
        lens = lens == .back ? .front : .back
        if lens == .front { torch = false }
        scheduleUpdate(immediate: true)
    }

    private func scheduleUpdate(immediate: Bool = false) {
        guard kind == .camera, phase != .idle, let client else { return }
        updateTask?.cancel()
        let update = WirelessCameraUpdate(
            lens: lens, zoom: Float(min(max(zoom, 1), maxZoom)), torch: torch && torchAvailable && lens == .back,
            bitrateBps: Self.cameraBitrate, rotationLock: orientation.lock
        )
        updateTask = Task { [weak self] in
            // Coalesce slider drags into one RPC every ~120 ms.
            if !immediate { try? await Task.sleep(nanoseconds: 120_000_000) }
            guard !Task.isCancelled else { return }
            do {
                try await client.updateWirelessCamera(update: update)
            } catch {
                self?.setStatus(Self.message(for: error))
            }
        }
    }

    /// Copies the current frame (upright) to the pasteboard and saves it to ~/Downloads/Conduit.
    func snapshot() {
        guard let picture = lastPicture else { return setStatus("No frame yet") }
        Task { [weak self] in
            let png = await Task.detached(priority: .userInitiated) { Self.pngData(picture) }.value
            guard let self else { return }
            guard let png else { return self.setStatus("Could not capture the frame") }
            _ = await self.clipboard.copyImageToPasteboard(png)
            if let url = Self.saveSnapshot(png) {
                self.setStatus("Snapshot copied and saved as \(url.lastPathComponent)")
            } else {
                self.setStatus("Snapshot copied")
            }
        }
    }

    nonisolated private static func pngData(_ picture: DecodedPicture) -> Data? {
        var image = CIImage(cvPixelBuffer: picture.pixels)
        switch picture.rotation {
        case 90: image = image.oriented(.right)
        case 180: image = image.oriented(.down)
        case 270: image = image.oriented(.left)
        default: break
        }
        let ctx = CIContext(options: [.useSoftwareRenderer: false])
        guard let cg = ctx.createCGImage(image, from: image.extent) else { return nil }
        return NSBitmapImageRep(cgImage: cg).representation(using: .png, properties: [:])
    }

    private static func saveSnapshot(_ png: Data) -> URL? {
        guard let downloads = FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first else { return nil }
        let root = downloads.appendingPathComponent("Conduit", isDirectory: true)
        guard (try? FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)) != nil else { return nil }
        let stamp = ISO8601DateFormatter.string(from: Date(), timeZone: .current, formatOptions: [.withFullDate, .withTime])
            .replacingOccurrences(of: ":", with: "")
        guard let url = HandoffDestination.unique(in: root, name: "Camera \(stamp).png", exists: {
            FileManager.default.fileExists(atPath: $0.path)
        }) else { return nil }
        return (try? png.write(to: url, options: .withoutOverwriting)) != nil ? url : nil
    }

    // MARK: Mirror input

    func send(_ event: WirelessInputEvent) {
        guard kind == .mirror, phase == .streaming, let client else { return }
        // Sent even while the stream is view-only: the phone reports Conduit Input only when the
        // stream starts, and it may have been turned on since. The phone answers 503 while it is
        // still off, so the gesture itself tells which it is (the view-only pill already says so).
        Task { [weak self] in
            do {
                try await client.sendWirelessInput(event: event)
                guard let self, !self.inputAvailable else { return }
                self.inputAvailable = true
                self.window?.refresh()
            } catch ConduitError.Remote(let status) where status == 503 {
                guard let self, self.inputAvailable else { return }
                self.inputAvailable = false
                self.window?.refresh()
            } catch {
                // A dropped gesture is not worth an error banner.
            }
        }
    }

    // MARK: Live pointer (phones with CAP_LIVE_INPUT)

    /// One live pointer step from the viewer (normalized 0...1). Sent in order, one call at a
    /// time; moves queued meanwhile travel together in the next call.
    func touch(_ action: PhoneInputQueue.Action, x: Double, y: Double) {
        guard acceptsLiveInput else { return }
        let now = ProcessInfo.processInfo.systemUptime
        switch action {
        case .down: inputs.down(x: x, y: y, at: now)
        case .move: inputs.move(x: x, y: y, at: now)
        case .up: inputs.up(x: x, y: y, at: now)
        case .cancel: inputs.cancel()
        }
        pumpInput()
    }

    /// A mouse-wheel step at (x, y) moving the content by (dx, dy) of the screen.
    func wheel(x: Double, y: Double, dx: Double, dy: Double) {
        guard acceptsLiveInput else { return }
        inputs.wheel(x: x, y: y, dx: dx, dy: dy)
        pumpInput()
    }

    /// Presses Paste on the phone, for what was put on its clipboard.
    func pasteOnPhone() {
        guard acceptsLiveInput else { return }
        inputs.edit(.paste)
        pumpInput()
    }

    /// A key press from the viewer. Returns false when the Mac should handle it itself
    /// (Cmd+W, Cmd+Q, or no typing on this phone).
    @discardableResult
    func type(_ action: PhoneKeys.Action) -> Bool {
        guard acceptsLiveInput else { return false }
        switch action {
        case .ignore:
            return false
        case .back:
            inputs.back()
            pumpInput()
            return true
        default:
            break
        }
        guard liveKeyboard else { return false }
        switch action {
        case .text(let t): inputs.text(t)
        case .key(let code, let meta): inputs.key(code: code, meta: meta)
        case .edit(let e): inputs.edit(e)
        case .pasteFromMac:
            // The user pasted into the phone on purpose: the Mac's clipboard text goes in as
            // typed text (never logged). A picture or file goes its own way. Nothing: the phone's own paste.
            if let source = HandOverSource(.general) {
                onHandOver?(source)
                return true
            } else if let s = NSPasteboard.general.string(forType: .string), !s.isEmpty {
                inputs.text(String(s.prefix(Self.maxPasteCharacters)))
            } else {
                inputs.edit(.paste)
            }
        case .back, .ignore:
            return false
        }
        pumpInput()
        return true
    }

    private var acceptsLiveInput: Bool { kind == .mirror && phase == .streaming && liveInput }

    /// A paste into the phone is typed in 1 KiB pieces; past this it is the clipboard's job.
    private static let maxPasteCharacters = 16_384

    /// Drains the queue with one call in flight. Everything here runs on the main actor, so an
    /// item queued while the last call returns is never stranded: the loop re-checks before it
    /// clears `inputPump`, with no suspension in between.
    private func pumpInput() {
        guard inputPump == nil, let client else { return }
        inputPumpGeneration &+= 1
        let generation = inputPumpGeneration
        inputPump = Task { [weak self] in
            while !Task.isCancelled {
                guard let self, let item = self.inputs.next() else { break }
                await self.deliver(item, client: client)
            }
            guard let self, self.inputPumpGeneration == generation else { return }
            self.inputPump = nil
        }
    }

    private func deliver(_ item: PhoneInputQueue.Item, client: ConduitClient) async {
        do {
            try await send(item, client: client)
            if !inputAvailable {
                inputAvailable = true
                window?.refresh()
            }
        } catch ConduitError.Remote(let status) where status == 503 {
            if inputAvailable {
                inputAvailable = false
                window?.refresh()
            }
        } catch ConduitError.Remote(let status) where status == 404 {
            // The phone lacks this kind of input after all.
            switch item {
            case .key, .text, .edit:
                liveKeyboard = false
            case .touch, .wheel:
                liveInput = false
                inputs.reset()
            case .back:
                break
            }
        } catch {
            // A lost lift would leave the phone pressing: try it once more. Anything else is not
            // worth an error banner; the phone also lifts a pointer idle for 10 s on its own.
            if case .touch(let step) = item, step.action == .up || step.action == .cancel {
                try? await send(item, client: client)
            }
        }
    }

    private func send(_ item: PhoneInputQueue.Item, client: ConduitClient) async throws {
        switch item {
        case .touch(let step):
            try await client.sendWirelessTouch(event: Self.ffi(step))
        case .wheel(let x, let y, let dx, let dy):
            try await client.sendWirelessScroll(
                event: WirelessScrollEvent(x: Float(x), y: Float(y), dx: Float(dx), dy: Float(dy))
            )
        case .key(let code, let meta):
            try await client.sendWirelessKey(keycode: code, meta: meta)
        case .text(let t):
            try await client.sendWirelessText(text: t)
        case .edit(let e):
            try await client.sendWirelessEdit(action: Self.ffi(e))
        case .back:
            try await client.sendWirelessInput(
                event: WirelessInputEvent(kind: .back, x0: 0, y0: 0, x1: 0, y1: 0, durationMs: 0)
            )
        }
    }

    private func resetLiveInput() {
        inputPump?.cancel()
        inputPump = nil
        inputPumpGeneration &+= 1
        inputs.reset()
    }

    private static func ffi(_ step: PhoneInputQueue.Step) -> WirelessTouchEvent {
        let action: WirelessTouchAction
        switch step.action {
        case .down: action = .down
        case .move: action = .move
        case .up: action = .up
        case .cancel: action = .cancel
        }
        return WirelessTouchEvent(
            action: action,
            points: step.points.map { WirelessTouchPoint(x: Float($0.x), y: Float($0.y), dtMs: $0.dtMs) }
        )
    }

    private static func ffi(_ e: PhoneInputQueue.Edit) -> WirelessEditAction {
        switch e {
        case .selectAll: return .selectAll
        case .cut: return .cut
        case .copy: return .copy
        case .paste: return .paste
        }
    }

    func sendNavigation(_ k: WirelessInputKind) {
        send(WirelessInputEvent(kind: k, x0: 0, y0: 0, x1: 0, y1: 0, durationMs: 0))
    }

    // MARK: Window

    private func openWindow(for k: WirelessStreamKind) {
        if let window, window.kind == k {
            window.showWindow(nil)
            window.refresh()
            return
        }
        window?.close()
        let w = WirelessVideoWindowController(controller: self, kind: k)
        window = w
        w.present()
    }

    private func setStatus(_ line: String) {
        statusLine = line
        window?.refresh()
        onChange?()
    }

    // MARK: Messages

    private static func message(for reason: WirelessStopReason) -> String? {
        switch reason {
        case .none, .stoppedByMac: return nil
        case .stoppedOnPhone: return "Stopped on the phone"
        case .consentDenied: return "Screen sharing wasn't allowed on the phone"
        case .permissionMissing: return "Allow Camera for Conduit on the phone (Wireless Camera & Screen card)"
        case .encoderFailed: return "The phone's video encoder stopped"
        case .captureFailed: return "The phone couldn't capture video"
        case .replaced: return "Another stream started"
        case .disconnected: return "Phone disconnected"
        case .busy: return "The camera is in use by another app on the phone"
        }
    }

    private static func message(for error: Error) -> String {
        guard let e = error as? ConduitError else { return "Couldn't start the stream" }
        switch e {
        case .NotConnected: return "Phone not connected"
        case .Timeout: return "The phone didn't answer in time"
        case .Remote(let status) where status == 404: return "Update Conduit on the phone to stream over Wi-Fi"
        case .Remote(let status) where status == 503: return "Wireless streaming isn't available on the phone"
        case .Remote(let status): return "The phone answered with status \(status)"
        case .InvalidArgument: return "Invalid stream settings"
        default: return "Couldn't start the stream"
        }
    }
}
