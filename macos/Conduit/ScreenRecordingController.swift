import AppKit
import ConduitHelpers
import ConduitScrcpy

/// Recording the phone's screen through scrcpy `--record`, with the camera recording's folder, format, checks
/// and stop order: SIGINT first, then the file is looked at, and quitting waits for it. Recordings stay on
/// this Mac.
@MainActor
final class ScreenRecordingController: ObservableObject {
    typealias Phase = CameraRecordingController.Phase
    typealias Take = CameraRecordingController.Take

    @Published private(set) var phase: Phase = .idle
    @Published private(set) var elapsed: TimeInterval = 0
    @Published private(set) var liveBytes: UInt64 = 0
    @Published private(set) var lastRecording: Take?
    @Published private(set) var lastError: String?

    /// The phase, the last recording or the error changed (not each second).
    var onChange: (() -> Void)?
    /// scrcpy can reach the phone; the encrypted H.264 picture runs instead.
    var scrcpyReachesPhone: () -> Bool = { false }
    var mirrorsWithoutScrcpy: () -> Bool = { false }

    private let scrcpy: ScrcpySessionManager
    private let gameMode: GameModeController
    /// Folder and format are chosen once, for both kinds of recording.
    private let camera: CameraRecordingController
    private var target: URL?
    private var startToken = UUID()
    private var startedAt: ContinuousClock.Instant?
    private var tickTask: Task<Void, Never>?
    /// The Mirror is opening for the recording, or again after it.
    private var isOpening = false
    /// Stopped while the Mirror was still opening.
    private var stopWanted = false
    private var isChecking = false
    /// The file is checked; what it came to waits for the Mirror to be back.
    private var result: String??
    private var idleWaiters: [UUID: CheckedContinuation<Void, Never>] = [:]

    init(scrcpy: ScrcpySessionManager, gameMode: GameModeController, camera: CameraRecordingController) {
        self.scrcpy = scrcpy
        self.gameMode = gameMode
        self.camera = camera
        scrcpy.onRecordingClosed = { [weak self] key, status, message in
            if key == .screen { self?.closed(status: status, message: message) }
        }
        gameMode.isRecording = { [weak self] in self?.isActive ?? false }
    }

    var isActive: Bool { phase != .idle }

    /// Why Record would do nothing right now.
    var refusal: String? {
        if case .refused(let why) = plan { return why }
        return nil
    }

    var canToggle: Bool {
        switch phase {
        case .idle: return refusal == nil
        case .starting, .recording: return true
        case .finalizing: return false
        }
    }

    var folder: URL { camera.directoryURL }
    var format: CameraRecordingFormat { camera.settings.format }

    private var plan: ScreenRecordingStart {
        ScreenRecordingStart.decide(mirror, scrcpyReachesPhone: scrcpyReachesPhone())
    }

    private var mirror: ScreenRecordingStart.Mirror {
        if mirrorsWithoutScrcpy() { return .withoutScrcpy }
        if gameMode.isSwitching { return .busy }
        if let running = scrcpy.requested(for: .screen) {
            if case .screen(let o) = running.mode { return .open(ownDisplay: o.flexDisplay) }
            return .busy
        }
        return scrcpy.exitSignal(for: .screen) != nil || scrcpy.isRunning(.screen) ? .busy : .closed
    }

    // MARK: Actions

    func toggle() {
        switch phase {
        case .idle: start()
        case .starting, .recording: stop()
        case .finalizing: break
        }
    }

    func start() {
        guard phase == .idle else { return }
        if let refusal { return finish(refusal) }
        let token = UUID()
        startToken = token
        (lastError, elapsed, liveBytes, stopWanted, result) = (nil, 0, 0, false, nil)
        phase = .starting
        onChange?()
        let (directory, format) = (folder, format)
        Task {
            let picked = await Task.detached(priority: .userInitiated) {
                CameraRecordingController.prepareFile(in: directory, format: format, prefix: ScreenRecordingStart.filePrefix)
            }.value
            // Stopped (or started again) while the file was being picked.
            guard startToken == token, phase == .starting else { return }
            switch picked {
            case .failure(let message): finish(message)
            case .success(let url): await open(url)
            }
        }
    }

    private func open(_ url: URL) async {
        // The Mirror may have come or gone meanwhile.
        let plan = plan
        if case .refused(let why) = plan { return finish(why) }
        target = url
        isOpening = true
        var problem: String?
        if plan == .reopen {
            _ = await gameMode.reopen { Self.record(to: url.path, in: &$0) }
        } else {
            var config = ScrcpyConfig(mode: .screen(scrcpy.screenOptions), windowTitle: "Conduit — Phone")
            Self.record(to: url.path, in: &config)
            do { try await scrcpy.start(.screen, config: config) } catch { problem = error.localizedDescription }
        }
        isOpening = false
        // It already ended: `closed` looks at the file, or has.
        if isChecking || result != nil { return settle() }
        guard phase == .starting, scrcpy.requested(for: .screen)?.recordPath == url.path else {
            // Being stopped: `closed` comes when scrcpy is gone.
            if scrcpy.exitSignal(for: .screen) != nil {
                if phase == .starting { finalizing() }
                return
            }
            let wasStopped = stopWanted || phase != .starting
            return finish(wasStopped ? nil : "Recording did not start: \(problem ?? scrcpy.lastError ?? "the Mirror was closed.")")
        }
        phase = .recording
        startedAt = .now
        startTicking(url)
        onChange?()
        if stopWanted { stop() }
    }

    private static func record(to path: String?, in config: inout ScrcpyConfig) {
        guard case .screen(var o) = config.mode else { return }
        o.recordPath = path
        config.mode = .screen(o)
    }

    /// Finishes the file; then the Mirror is back as it was.
    func stop() {
        switch phase {
        case .starting where target == nil:
            startToken = UUID()
            finish(nil)
        case .starting:
            stopWanted = true
        case .recording:
            finalizing()
            // Flex Display's apps end with it: opening it again would show an empty one.
            guard case .screen(let o)? = scrcpy.requested(for: .screen)?.mode, !o.flexDisplay else { return scrcpy.stop(.screen) }
            isOpening = true
            Task {
                _ = await gameMode.reopen { Self.record(to: nil, in: &$0) }
                isOpening = false
                // Its end is always reported before another one opens; this is for the case that it was not.
                if !isChecking, result == nil, scrcpy.exitSignal(for: .screen) == nil || scrcpy.requested(for: .screen) != nil {
                    closed(status: SIGKILL, message: nil)
                }
                settle()
            }
        case .idle, .finalizing:
            break
        }
    }

    /// Quitting, or changing phones: closes the Mirror and returns once the file is saved, or after `timeout`.
    func finishForTermination(timeout: Duration = .seconds(8)) async {
        guard isActive else { return }
        if phase == .starting, target == nil { return stop() }
        if phase != .finalizing { finalizing() }
        _ = await scrcpy.stopAndWait(sessionKey: .screen)
        guard isActive else { return }
        let id = UUID()
        let timer = Task { [weak self] in
            try? await Task.sleep(for: timeout)
            self?.idleWaiters.removeValue(forKey: id)?.resume()
        }
        await withCheckedContinuation { (c: CheckedContinuation<Void, Never>) in idleWaiters[id] = c }
        timer.cancel()
    }

    func revealLastRecording() {
        guard let take = lastRecording else { return }
        NSWorkspace.shared.activateFileViewerSelecting([take.url])
    }

    func clearError() {
        guard lastError != nil else { return }
        lastError = nil
        onChange?()
    }

    // MARK: The end of a take

    /// The scrcpy that wrote the file is gone, whoever ended it.
    private func closed(status: Int32, message: String?) {
        guard let url = target, !isChecking, result == nil else { return }
        isChecking = true
        let wallClock = startedAt.map { CameraRecordingController.seconds(.now - $0) } ?? 0
        if phase != .finalizing { finalizing() }
        let format = ScrcpyRecordFormat(pathExtension: url.pathExtension) ?? .mp4
        Task {
            let check = await CameraRecordingController.inspect(url, format: format)
            let verdict = RecordingVerdict(name: url.lastPathComponent, bytes: check.bytes, duration: check.duration,
                                           status: status, message: message)
            if verdict.isKept {
                lastRecording = Take(url: url, duration: check.duration ?? wallClock, bytes: check.bytes)
            } else {
                await Task.detached(priority: .utility) { CameraRecordingController.removeIfEmpty(url) }.value
            }
            isChecking = false
            result = .some(verdict.note)
            settle()
        }
    }

    private func settle() {
        guard !isOpening, let result else { return }
        finish(result)
    }

    private func finalizing() {
        phase = .finalizing
        tickTask?.cancel()
        onChange?()
    }

    private func finish(_ error: String?) {
        tickTask?.cancel()
        (tickTask, target, startedAt, result, stopWanted) = (nil, nil, nil, nil, false)
        lastError = error
        phase = .idle
        onChange?()
        let waiters = idleWaiters
        idleWaiters = [:]
        waiters.values.forEach { $0.resume() }
    }

    private func startTicking(_ file: URL) {
        tickTask?.cancel()
        tickTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(1))
                guard !Task.isCancelled else { return }
                let bytes = await Task.detached(priority: .utility) { CameraRecordingController.fileSize(file) }.value
                guard let self, !Task.isCancelled, self.phase == .recording, let startedAt = self.startedAt else { return }
                self.elapsed = CameraRecordingController.seconds(.now - startedAt)
                self.liveBytes = bytes
            }
        }
    }
}
