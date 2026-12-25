import AppKit
import AVFoundation
import ConduitHelpers
import ConduitScrcpy
import Foundation

/// Phone camera recording to a local file through scrcpy `--record` (USB or Wireless scrcpy).
///
/// - Record: picks `Conduit-Camera-<timestamp>.<ext>` in the chosen folder (created on demand),
///   then `CameraController.beginRecording` launches (or relaunches) scrcpy with `--record`.
/// - Stop Recording: scrcpy gets SIGINT and finalizes the file, the file is checked (exists,
///   non-empty, readable duration for MP4), kept as `lastRecording`, and the preview resumes.
/// - Stop Camera, closing the scrcpy window, or quitting end the take the same way without a
///   preview afterwards.
///
/// Live state is published on the main actor; the 1 s tick only re-renders views observing this
/// object. All file system work runs off the main thread. Recordings never leave this Mac.
@MainActor
final class CameraRecordingController: ObservableObject {
    enum Phase: Equatable {
        case idle
        /// Picking the file, or waiting for scrcpy to launch with `--record`.
        case starting
        case recording
        /// scrcpy is finalizing the file, or it is being checked.
        case finalizing
    }

    struct Take: Equatable {
        let url: URL
        let duration: TimeInterval
        let bytes: UInt64

        var fileName: String { url.lastPathComponent }
    }

    @Published private(set) var phase: Phase = .idle
    @Published private(set) var elapsed: TimeInterval = 0
    @Published private(set) var liveBytes: UInt64 = 0
    @Published private(set) var lastRecording: Take?
    @Published private(set) var lastError: String?
    @Published var settings: CameraRecordingSettings {
        didSet {
            guard settings != oldValue else { return }
            store.save(settings)
            onChange?()
        }
    }

    var isRecording: Bool { phase == .recording }
    var isActive: Bool { phase != .idle }
    /// Record / Stop Recording does something right now.
    var canToggle: Bool {
        switch phase {
        case .idle: return canRecord()
        case .starting, .recording: return true
        case .finalizing: return false
        }
    }

    /// Phase, settings, last recording or error changed (not on timer ticks).
    var onChange: (() -> Void)?
    /// After each 1 s update of `elapsed` and `liveBytes`.
    var onTick: (() -> Void)?
    /// Whether a recording can start: scrcpy is installed and the route is USB or Wireless
    /// scrcpy (the encrypted H.264 fallback has no recorder). Set by `AppEnvironment`.
    var canRecord: () -> Bool = { false }

    private let camera: CameraController
    private let store: CameraRecordingStore
    private var target: CameraController.RecordingTarget?
    /// Invalidates a start that is still picking its file name.
    private var startToken = UUID()
    private var startedAt: ContinuousClock.Instant?
    /// When Stop was asked for: the end of the take for the wall-clock duration.
    private var stopRequestedAt: ContinuousClock.Instant?
    private var tickTask: Task<Void, Never>?
    private var idleWaiters: [UUID: CheckedContinuation<Void, Never>] = [:]

    init(camera: CameraController, store: CameraRecordingStore = CameraRecordingStore()) {
        self.camera = camera
        self.store = store
        settings = store.load()
        camera.onRecordingStarted = { [weak self] target in self?.recordingStarted(target) }
        camera.onRecordingEnded = { [weak self] target, end in self?.recordingEnded(target, end) }
    }

    /// The folder the next recording goes to.
    var directoryURL: URL {
        CameraRecordingPlanner.directory(for: settings, moviesDirectory: Self.moviesDirectory)
    }

    private static var moviesDirectory: URL {
        FileManager.default.urls(for: .moviesDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSHomeDirectory()).appendingPathComponent("Movies", isDirectory: true)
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
        guard canRecord() else {
            lastError = "Recording needs scrcpy over USB or Wireless scrcpy."
            onChange?()
            return
        }
        let token = UUID()
        startToken = token
        lastError = nil
        elapsed = 0
        liveBytes = 0
        phase = .starting
        onChange?()
        let settings = settings
        let directory = directoryURL
        Task {
            let picked = await Task.detached(priority: .userInitiated) {
                Self.prepareFile(in: directory, format: settings.format)
            }.value
            // Stopped (or started again) while the file was being picked.
            guard self.startToken == token, self.phase == .starting else { return }
            switch picked {
            case .failure(let message):
                self.finish(error: message)
            case .success(let url):
                let target = CameraController.RecordingTarget(
                    url: url,
                    format: ScrcpyRecordFormat(rawValue: settings.format.rawValue) ?? .mp4,
                    includeMicrophone: settings.includeMicrophone
                )
                self.target = target
                self.camera.beginRecording(target)
            }
        }
    }

    /// Stop Recording: finalize the file, then the camera preview resumes.
    func stop() {
        switch phase {
        case .starting where target == nil:
            startToken = UUID()
            finish(error: nil)
        case .starting, .recording:
            phase = .finalizing
            stopRequestedAt = .now
            stopTicking()
            onChange?()
            camera.endRecording(resumePreview: true)
        case .idle, .finalizing:
            break
        }
    }

    /// App termination: stops the camera (the file is finalized with SIGINT) and returns once the
    /// take is saved, or after `timeout`.
    func finishForTermination(timeout: Duration = .seconds(8)) async {
        guard isActive else { return }
        if phase == .starting && target == nil {
            startToken = UUID()
            finish(error: nil)
            return
        }
        if phase != .finalizing {
            phase = .finalizing
            stopRequestedAt = .now
            stopTicking()
            onChange?()
        }
        camera.stop()
        await waitUntilIdle(timeout: timeout)
    }

    func chooseFolder() {
        let panel = NSOpenPanel()
        panel.title = "Choose a Folder for Camera Recordings"
        panel.prompt = "Use Folder"
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.canCreateDirectories = true
        panel.allowsMultipleSelection = false
        panel.directoryURL = directoryURL
        if #available(macOS 14.0, *) {
            NSApp.activate()
        } else {
            NSApp.activate(ignoringOtherApps: true)
        }
        panel.begin { [weak self] response in
            guard response == .OK, let url = panel.url else { return }
            MainActor.assumeIsolated {
                guard let self else { return }
                if CameraRecordingPlanner.isUsableDirectoryPath(url.path) {
                    self.settings.directoryPath = url.path
                    self.lastError = nil
                } else {
                    self.lastError = "That folder can't be used for recordings; pick another one."
                }
                self.onChange?()
            }
        }
    }

    /// Opens the recordings folder in Finder, creating the default one if needed.
    func openFolder() {
        let directory = directoryURL
        Task {
            let result = await Task.detached(priority: .userInitiated) { Self.ensureDirectory(directory) }.value
            if let message = result {
                self.lastError = message
                self.onChange?()
            } else {
                NSWorkspace.shared.open(directory)
            }
        }
    }

    func openLastRecording() {
        guard let take = lastRecording else { return }
        if !NSWorkspace.shared.open(take.url) {
            lastError = "\(take.fileName) could not be opened. It may have been moved or deleted."
            onChange?()
        }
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

    // MARK: Camera callbacks

    private func recordingStarted(_ started: CameraController.RecordingTarget) {
        guard started == target, phase == .starting else { return }
        phase = .recording
        startedAt = .now
        startTicking(file: started.url)
        onChange?()
    }

    private func recordingEnded(_ ended: CameraController.RecordingTarget, _ end: CameraController.RecordingEnd) {
        guard ended == target else { return }
        let wallClock = startedAt.map { Self.seconds((stopRequestedAt ?? .now) - $0) } ?? 0
        stopTicking()
        if phase != .finalizing {
            phase = .finalizing
            onChange?()
        }
        if case .cancelled = end {
            Task { [url = ended.url] in
                // A file scrcpy never wrote to is removed; anything else is kept.
                await Task.detached(priority: .utility) { Self.removeIfEmpty(url) }.value
                self.finish(error: nil)
            }
            return
        }
        if case .failed(let message) = end {
            finish(error: "Recording did not start: \(message)")
            return
        }
        let killed = end == .stopped(.killed)
        Task {
            let check = await Self.inspect(ended.url, format: ended.format)
            self.saved(ended.url, check: check, wallClock: wallClock, end: end, killed: killed)
        }
    }

    private func saved(_ url: URL, check: FileCheck, wallClock: TimeInterval,
                       end: CameraController.RecordingEnd, killed: Bool) {
        guard check.bytes > 0 else {
            var reason = "Nothing was recorded."
            if case .exited(let status, let message) = end, status != 0 {
                reason += " scrcpy stopped: \(message ?? "exit status \(status)")"
            }
            Task.detached(priority: .utility) { Self.removeIfEmpty(url) }
            finish(error: reason)
            return
        }
        let duration = check.duration ?? wallClock
        lastRecording = Take(url: url, duration: duration, bytes: check.bytes)
        var warning: String?
        if killed || (check.duration == nil && url.pathExtension.lowercased() == "mp4") {
            warning = "\(url.lastPathComponent) may be incomplete: scrcpy did not finish writing it."
        } else if let d = check.duration, wallClock > 0, d > wallClock + 60 {
            // The camera and microphone used different phone clocks; the bundled scrcpy-conduit
            // corrects this, Homebrew scrcpy does not.
            warning = "\(url.lastPathComponent) has a broken timeline (\(CameraRecordingPlanner.formatElapsed(d)) long). Record with Muted audio, or rebuild the bundled scrcpy (scripts/build-scrcpy.sh)."
        } else if case .exited(let status, let message) = end, status != 0 {
            warning = "Recording saved, but scrcpy stopped early: \(message ?? "exit status \(status)")"
        }
        finish(error: warning)
    }

    private func finish(error: String?) {
        stopTicking()
        target = nil
        startedAt = nil
        stopRequestedAt = nil
        lastError = error
        phase = .idle
        onChange?()
        let waiters = idleWaiters
        idleWaiters = [:]
        waiters.values.forEach { $0.resume() }
    }

    // MARK: Live timer

    private func startTicking(file: URL) {
        tickTask?.cancel()
        tickTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(1))
                guard !Task.isCancelled else { return }
                let bytes = await Task.detached(priority: .utility) { Self.fileSize(file) }.value
                guard let self, !Task.isCancelled, self.phase == .recording, let startedAt = self.startedAt else { return }
                self.elapsed = Self.seconds(ContinuousClock.now - startedAt)
                self.liveBytes = bytes
                self.onTick?()
            }
        }
    }

    private func stopTicking() {
        tickTask?.cancel()
        tickTask = nil
    }

    private func waitUntilIdle(timeout: Duration) async {
        guard isActive else { return }
        let id = UUID()
        let timer = Task { [weak self] in
            try? await Task.sleep(for: timeout)
            self?.idleWaiters.removeValue(forKey: id)?.resume()
        }
        await withCheckedContinuation { (cont: CheckedContinuation<Void, Never>) in
            idleWaiters[id] = cont
        }
        timer.cancel()
    }

    static func seconds(_ d: Duration) -> TimeInterval {
        let c = d.components
        return TimeInterval(c.seconds) + TimeInterval(c.attoseconds) / 1e18
    }

    // MARK: File system (off the main thread)

    enum PickedFile: Sendable {
        case success(URL)
        case failure(String)
    }

    struct FileCheck: Sendable {
        let bytes: UInt64
        /// From the file itself (MP4); nil for MKV, which AVFoundation can't read, or an
        /// unreadable MP4.
        let duration: TimeInterval?
    }

    nonisolated static func prepareFile(in directory: URL, format: CameraRecordingFormat,
                                        prefix: String = CameraRecordingPlanner.filePrefix) -> PickedFile {
        if let message = ensureDirectory(directory) { return .failure(message) }
        guard FileManager.default.isWritableFile(atPath: directory.path) else {
            return .failure("Conduit can't write to \(directory.lastPathComponent). Choose another folder.")
        }
        let name = CameraRecordingPlanner.fileName(for: Date(), format: format, prefix: prefix) { candidate in
            FileManager.default.fileExists(atPath: directory.appendingPathComponent(candidate).path)
        }
        guard let name else { return .failure("Could not pick a new file name in \(directory.lastPathComponent).") }
        let url = directory.appendingPathComponent(name, isDirectory: false)
        guard ScrcpyCommandBuilder.isValidRecordPath(url.path) else {
            return .failure("The folder path can't be passed to scrcpy. Choose another folder.")
        }
        return .success(url)
    }

    /// nil on success, else a message for the user.
    nonisolated private static func ensureDirectory(_ directory: URL) -> String? {
        var isDirectory: ObjCBool = false
        if FileManager.default.fileExists(atPath: directory.path, isDirectory: &isDirectory) {
            return isDirectory.boolValue ? nil : "\(directory.lastPathComponent) is a file, not a folder."
        }
        do {
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
            return nil
        } catch {
            return "Could not create \(directory.path): \(error.localizedDescription)"
        }
    }

    nonisolated static func fileSize(_ url: URL) -> UInt64 {
        let attributes = try? FileManager.default.attributesOfItem(atPath: url.path)
        return (attributes?[.size] as? NSNumber)?.uint64Value ?? 0
    }

    nonisolated static func removeIfEmpty(_ url: URL) {
        if FileManager.default.fileExists(atPath: url.path), fileSize(url) == 0 {
            try? FileManager.default.removeItem(at: url)
        }
    }

    nonisolated static func inspect(_ url: URL, format: ScrcpyRecordFormat) async -> FileCheck {
        let bytes = await Task.detached(priority: .utility) { fileSize(url) }.value
        guard bytes > 0, format == .mp4 else { return FileCheck(bytes: bytes, duration: nil) }
        let asset = AVURLAsset(url: url)
        guard let duration = try? await asset.load(.duration), duration.isNumeric, duration.seconds > 0 else {
            return FileCheck(bytes: bytes, duration: nil)
        }
        return FileCheck(bytes: bytes, duration: duration.seconds)
    }
}
