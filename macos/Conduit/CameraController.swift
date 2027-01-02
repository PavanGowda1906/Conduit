import ConduitHelpers
import Foundation
import ConduitScrcpy

/// Phone camera preview through scrcpy (`--video-source=camera`) that stays upright.
///
/// In Auto orientation it reads the sensor mounting (`get_camera_sensors`) and asks the phone to
/// watch its physical orientation (`set_camera_orientation_watch(true)`), which works with
/// Auto-Rotate off. When the phone reports a new quadrant the bundled scrcpy rotates its window
/// in place (SIGUSR1/SIGUSR2), so the camera is never released and the preview stays open. If the
/// bundled client is unavailable it falls back to relaunching scrcpy with a new
/// `--capture-orientation`. Watching is switched off as soon as the preview ends, the mode goes
/// manual, or the tunnel drops (the phone stops it on its side too).
///
/// Recording relaunches the same process with `--record` (`beginRecording`). Lens, size, zoom,
/// torch and capture orientation are pinned while it records, so nothing relaunches mid-take;
/// Auto orientation keeps the window upright with runtime rotation, while the file keeps the
/// orientation the take started with. Every stop path finalizes the file (SIGINT, see
/// `ScrcpySessionManager.stopAndWait`).
@MainActor
final class CameraController {
    enum OrientationMode: Equatable {
        case auto
        /// "0", "90", "180" or "270".
        case manual(String)
    }

    /// The file a recording writes, its container and whether the phone mic is included.
    struct RecordingTarget: Equatable, Sendable {
        let url: URL
        let format: ScrcpyRecordFormat
        let includeMicrophone: Bool
    }

    /// How a recording's scrcpy process ended.
    enum RecordingEnd: Equatable {
        /// Conduit stopped it (Stop Recording, Stop Camera, quit).
        case stopped(ScrcpySessionManager.StopOutcome)
        /// scrcpy exited on its own: window closed, phone unplugged, or an error.
        case exited(status: Int32, message: String?)
        /// scrcpy could not be launched for it.
        case failed(String)
        /// It was stopped before scrcpy was launched for it.
        case cancelled
    }

    private(set) var isRunning = false
    private(set) var statusLine = ""
    private(set) var facing = savedChoices.facing { didSet { saveChoices() } }
    private(set) var orientationMode = savedChoices.angle.map(OrientationMode.manual) ?? .auto { didSet { saveChoices() } }
    var aspectRatio = savedChoices.aspectRatio { didSet { saveChoices(); optionsChanged() } }
    var zoom = savedChoices.zoom { didSet { saveChoices(); optionsChanged() } }
    /// Per preview: it goes back off whenever the camera stops, so a later start (a recording,
    /// the menu, a shortcut) never lights the LED unasked. `AppEnvironment.toggleCamera` carries
    /// a lit phone flashlight over.
    var torch = false { didSet { optionsChanged() } }
    var onChange: (() -> Void)?
    /// The scrcpy process recording to the target is running.
    var onRecordingStarted: ((RecordingTarget) -> Void)?
    /// Once per target passed to `beginRecording`, after its process is gone (or never started).
    var onRecordingEnded: ((RecordingTarget, RecordingEnd) -> Void)?

    /// Recording asked for: the next (re)launch records to it.
    private(set) var recording: RecordingTarget?
    /// The recording the running scrcpy process writes.
    private var activeRecording: RecordingTarget?
    /// The recording a launch in flight writes.
    private var launchingRecording: RecordingTarget?
    /// Camera options the running recording was launched with; changes made meanwhile wait for
    /// the take to end instead of relaunching scrcpy (which would end the file).
    private var recordingBase: ScrcpyCameraOptions?

    /// Lens and orientation changes are refused while a recording is asked for or running.
    var isRecordingLocked: Bool { recording != nil || activeRecording != nil }

    /// The phone has both cameras, and none is being recorded.
    var canSwitchLens: Bool { !isRecordingLocked && hasBothLenses }

    /// False only when the phone said so.
    var hasBothLenses: Bool { sensors.map { $0.hasFront && $0.hasBack } ?? true }

    private let manager: ScrcpySessionManager
    private var client: ConduitClient?
    private var subscription: FfiSubscription?
    private var tunnelActive = false
    private var watching = false
    private var sensors: CameraSensors?
    private(set) var physicalDeg: UInt16 = 0
    /// Options of the scrcpy process that is running right now.
    private var launched: ScrcpyCameraOptions?
    /// Physical orientation the running process captured with. Runtime display rotation is
    /// applied relative to this angle.
    private var launchPhysicalDeg: UInt16 = 0
    /// Clockwise display steps already applied to the running scrcpy window (0...3).
    private var displaySteps = 0
    private var reconcileTask: Task<Void, Never>?
    private var reconcileAgain = false
    private var orientationDebounceTask: Task<Void, Never>?

    private static let orientationDebounce: Duration = .milliseconds(500)
    /// Caps high-MP camera sensors (e.g. 4080×3060 / 3264×2448), to 1920px unless the user picks another, so
    /// MediaCodec/VideoToolbox stays on 16/32-aligned frames without encoder retries or torn first frames.
    var quality = CameraQuality(saved: UserDefaults.standard.string(forKey: DefaultsKey.cameraQuality.rawValue)) {
        didSet {
            guard quality != oldValue else { return }
            UserDefaults.standard.set(quality.rawValue, forKey: DefaultsKey.cameraQuality.rawValue)
            optionsChanged()
        }
    }

    private static var savedChoices: SavedCameraChoices {
        SavedCameraChoices(saved: UserDefaults.standard.dictionary(forKey: DefaultsKey.cameraOptions.rawValue))
    }

    private func saveChoices() {
        var angle: String?
        if case .manual(let degrees) = orientationMode { angle = degrees }
        UserDefaults.standard.set(SavedCameraChoices(facing: facing, angle: angle, aspectRatio: aspectRatio, zoom: zoom).saved,
                                  forKey: DefaultsKey.cameraOptions.rawValue)
    }

    /// Typical phone mounting, used until (or if) the phone answers `camera.sensors`.
    private static let fallbackSensors = CameraSensors(backOrientation: 90, frontOrientation: 270, hasBack: true, hasFront: true)

    init(manager: ScrcpySessionManager) {
        self.manager = manager
    }

    func attach(_ client: ConduitClient) {
        subscription?.cancel()
        self.client = client
        // R-03: an ordered stream drained by one main-actor task.
        subscription = FfiSubscription(
            FfiStream<CameraOrientationUpdate>(),
            subscribe: { client.subscribeCameraOrientation(listener: $0).cancel },
            handle: { [weak self] event in self?.handle(event) }
        )
    }

    /// The client was shut down (R-01): cancel its subscriptions and let go of it.
    func detach() {
        subscription?.cancel()
        subscription = nil
        client = nil
        // The next client may be another phone's.
        sensors = nil
    }

    func connectionChanged(active: Bool) {
        guard active != tunnelActive else { return }
        tunnelActive = active
        if !active {
            // The phone unregisters its listener when the session closes.
            watching = false
            return
        }
        Task {
            await learnSensors()
            guard isRunning else { return }
            await prepare()
            scheduleReconcile()
        }
    }

    /// Which cameras this phone has, and how they are built in.
    private func learnSensors() async {
        guard sensors == nil, tunnelActive, let client else { return }
        let told = try? await client.getCameraSensors()
        // Another phone may be here by now.
        guard let told, client === self.client else { return }
        sensors = told
        // The lens was chosen on another phone.
        if facing == .front ? !told.hasFront && told.hasBack : !told.hasBack && told.hasFront { facing = facing.toggled }
        onChange?()
    }

    // MARK: Actions

    func toggle() {
        if isRunning { stop() } else { start() }
    }

    func start() {
        guard !isRunning else { return }
        isRunning = true
        statusLine = "Starting phone camera…"
        onChange?()
        Task {
            await prepare()
            scheduleReconcile()
        }
    }

    func stop() {
        guard isRunning else { return }
        orientationDebounceTask?.cancel()
        isRunning = false
        statusLine = ""
        torch = false
        dropRecordingRequest()
        onChange?()
        Task {
            await disableWatch()
            scheduleReconcile()
        }
    }

    func setFacing(_ next: ScrcpyCameraFacing) {
        guard next != facing, !isRecordingLocked else { return }
        if let s = sensors, !(next == .front ? s.hasFront : s.hasBack) {
            statusLine = "This phone has no \(next.rawValue) camera"
            onChange?()
            return
        }
        facing = next
        if facing == .front && torch {
            torch = false
            return
        }
        optionsChanged()
    }

    func setOrientationMode(_ mode: OrientationMode) {
        if case .manual(let v) = mode, !ScrcpyCommandBuilder.captureOrientations.contains(v) { return }
        // Its relaunch would end the recording.
        guard mode != orientationMode, !isRecordingLocked else { return }
        orientationMode = mode
        onChange?()
        guard isRunning else { return }
        Task {
            if mode == .auto { await enableWatch() } else { await disableWatch() }
            // The capture transform changes with the mode, and any runtime display rotation
            // from the old mode must be cleared. One clean relaunch does both.
            launchPhysicalDeg = physicalDeg
            displaySteps = 0
            launched = nil
            scheduleReconcile()
        }
    }

    // MARK: Recording

    /// Records to `target`. A running preview is relaunched with `--record`, keeping lens, size,
    /// zoom and torch, with an orientation that is upright right now; an idle camera starts
    /// recording directly.
    func beginRecording(_ target: RecordingTarget) {
        guard recording == nil, activeRecording == nil, launchingRecording == nil else { return }
        recording = target
        recordingBase = nil
        onChange?()
        if isRunning { scheduleReconcile() } else { start() }
    }

    /// Ends the recording: the file is finalized, then the plain preview relaunches
    /// (`resumePreview`) or the camera stops.
    func endRecording(resumePreview: Bool) {
        guard recording != nil else { return }
        dropRecordingRequest()
        if resumePreview {
            onChange?()
            scheduleReconcile()
        } else {
            stop()
        }
    }

    /// Clears the request. If scrcpy never launched for it, reports it as cancelled right away;
    /// otherwise stopping (or the exit of) its process reports how it ended.
    private func dropRecordingRequest() {
        guard let target = recording else { return }
        recording = nil
        recordingBase = nil
        if activeRecording != target && launchingRecording != target {
            onRecordingEnded?(target, .cancelled)
        }
    }

    /// The camera scrcpy process ended on its own (window closed, device gone, camera error).
    func sessionEnded(status: Int32, message: String?) {
        launched = nil
        displaySteps = 0
        if let ended = activeRecording {
            // scrcpy finalizes the file itself on window close and on a lost device.
            activeRecording = nil
            if recording == ended {
                recording = nil
                recordingBase = nil
            }
            onRecordingEnded?(ended, .exited(status: status, message: message))
        }
        guard isRunning else { return }
        isRunning = false
        torch = false
        dropRecordingRequest()
        statusLine = status == 0 ? "" : "Phone camera stopped: \(message ?? "scrcpy exited with status \(status)")"
        onChange?()
        Task { await disableWatch() }
    }

    // MARK: Orientation

    private func handle(_ update: CameraOrientationUpdate) {
        switch update {
        case .changed(let o):
            guard watching else { return } // late push after we stopped watching
            physicalDeg = o.physicalDeg
            onChange?()
            if isRunning && orientationMode == .auto {
                orientationDebounceTask?.cancel()
                orientationDebounceTask = Task { [weak self] in
                    try? await Task.sleep(for: Self.orientationDebounce)
                    guard !Task.isCancelled, let self else { return }
                    if self.isRunning && self.orientationMode == .auto {
                        self.scheduleReconcile()
                    }
                }
            }
        case .offline:
            orientationDebounceTask?.cancel()
            watching = false
            onChange?()
        }
    }

    /// Fetches sensor facts and starts watching (Auto only). Without a tunnel the preview still
    /// starts, using the typical mounting and the last known orientation.
    private func prepare() async {
        await learnSensors()
        if orientationMode == .auto { await enableWatch() }
        // stop() may have run while we were waiting on the phone.
        if !isRunning { await disableWatch() }
    }

    private func enableWatch() async {
        guard let client, tunnelActive, !watching else { return }
        do {
            let now = try await client.setCameraOrientationWatch(enabled: true)
            watching = true
            if let now { physicalDeg = now.physicalDeg }
            onChange?()
        } catch {
            statusLine = "Auto orientation unavailable; using the last known orientation"
            onChange?()
        }
    }

    private func disableWatch() async {
        guard watching else { return }
        watching = false
        guard let client, tunnelActive else { return }
        _ = try? await client.setCameraOrientationWatch(enabled: false)
    }

    private func optionsChanged() {
        onChange?()
        if isRunning { scheduleReconcile() }
    }

    /// The preview options, pinned to `recordingBase` while recording, plus the recording fields.
    private func desiredOptions() -> ScrcpyCameraOptions {
        var o = recordingBase ?? previewOptions()
        if let r = recording {
            o.recordPath = r.url.path
            o.recordFormat = r.format
            o.recordAudio = r.includeMicrophone
        }
        return o
    }

    private func previewOptions() -> ScrcpyCameraOptions {
        let orientation: String
        switch orientationMode {
        case .manual(let v):
            orientation = v
        case .auto:
            let s = sensors ?? Self.fallbackSensors
            let isFront = facing == .front
            // With runtime rotation the device-side transform stays pinned to the launch
            // orientation; the window is rotated later instead. Without it, follow the phone so
            // the relaunch still produces an upright picture.
            let physical = manager.supportsRuntimeRotation ? launchPhysicalDeg : physicalDeg
            orientation = computeCameraCaptureOrientation(
                isFront: isFront,
                sensorDeg: isFront ? s.frontOrientation : s.backOrientation,
                physicalDeg: physical
            )
        }
        return ScrcpyCameraOptions(facing: facing, aspectRatio: aspectRatio, maxSize: quality.maxSize, bitRate: quality.bitRate,
                                   zoom: zoom, torch: torch && facing == .back, captureOrientation: orientation)
    }

    // MARK: Process reconciliation

    /// Brings the scrcpy process in line with the desired options. Only one loop runs at a time;
    /// changes that arrive while it works are picked up on its next pass, so a burst of rotations
    /// collapses into one update.
    private func scheduleReconcile() {
        if reconcileTask != nil {
            reconcileAgain = true
            return
        }
        reconcileTask = Task { [weak self] in
            guard let self else { return }
            repeat {
                self.reconcileAgain = false
                await self.reconcileLoop()
            } while self.reconcileAgain
            self.reconcileTask = nil
        }
    }

    private func reconcileLoop() async {
        var place: ScrcpyWindowPlace?
        while true {
            let running = manager.isRunning(.camera)
            var want = isRunning ? desiredOptions() : nil

            // A (re)start pins the physical angle used by --capture-orientation. Runtime display
            // rotation is relative to that angle, so it must not drift while the process lives.
            if let target = want, launched != target || !running {
                launchPhysicalDeg = physicalDeg
                want = desiredOptions()
            }

            if want == launched {
                if want != nil {
                    if manager.isRunning(.camera) {
                        applyDisplayRotationIfNeeded()
                        if ["Starting", "Rotating", "Saving", "Switching"].contains(where: statusLine.hasPrefix) {
                            statusLine = ""
                            onChange?()
                        }
                        return
                    }
                } else if !manager.isRunning(.camera) {
                    return
                }
            }

            if launched != nil || manager.isRunning(.camera) {
                if let want {
                    // The new window takes the old one's place, if its picture has the same shape.
                    if let launched, launched.aspectRatio == want.aspectRatio, let pid = manager.pid(for: .camera) {
                        place = await ScrcpyWindowLocator.place(pid: pid)
                    }
                    if launched?.isRecording == true && !want.isRecording {
                        statusLine = "Saving recording…"
                    } else if want.isRecording && launched?.isRecording != true {
                        statusLine = "Starting recording…"
                    } else if let launched, launched.facing != want.facing {
                        statusLine = "Switching camera…"
                    } else {
                        statusLine = "Rotating phone camera…"
                    }
                    onChange?()
                }
                // Wait for the real exit so the phone camera is free (no CAMERA_IN_USE on relaunch).
                // A recording gets SIGINT first, so its file is finalized before the relaunch.
                let ending = activeRecording
                let outcome = await manager.stopAndWait(sessionKey: .camera)
                launched = nil
                displaySteps = 0
                if let ending, activeRecording == ending {
                    activeRecording = nil
                    onRecordingEnded?(ending, .stopped(outcome))
                }
                // The request may have changed while stopping (Stop Recording right after
                // Record): decide again instead of launching what was wanted before.
                continue
            }
            guard let want, isRunning else { continue }
            let target = want.isRecording ? recording : nil
            launchingRecording = target
            do {
                var config = ScrcpyConfig(mode: .camera(want), windowTitle: "Conduit — Phone Camera")
                config.place = place
                place = nil
                try await manager.start(.camera, config: config)
                launchingRecording = nil
                launched = want
                displaySteps = 0
                if let target {
                    activeRecording = target
                    // Still wanted: pin the options. Otherwise the next pass stops it and reports the end.
                    if recording == target {
                        recordingBase = want.previewOnly
                        onRecordingStarted?(target)
                    }
                }
                applyDisplayRotationIfNeeded()
            } catch {
                launchingRecording = nil
                if let target {
                    if recording == target {
                        recording = nil
                        recordingBase = nil
                    }
                    onRecordingEnded?(target, .failed(error.localizedDescription))
                }
                isRunning = false
                dropRecordingRequest()
                statusLine = error.localizedDescription
                onChange?()
                await disableWatch()
                return
            }
        }
    }

    /// Rotates the running scrcpy window by the shortest number of 90° steps that keeps the
    /// preview upright. No-op for a locked manual angle or the Homebrew scrcpy fallback.
    private func applyDisplayRotationIfNeeded() {
        guard isRunning, orientationMode == .auto, manager.supportsRuntimeRotation else { return }
        let target = CameraDisplayRotation.targetSteps(
            isFront: facing == .front,
            launchDegrees: launchPhysicalDeg,
            currentDegrees: physicalDeg
        )
        let delta = CameraDisplayRotation.deltaSteps(from: displaySteps, to: target)
        guard delta != 0, manager.rotateCameraDisplay(clockwise: delta) else { return }
        displaySteps = (displaySteps + delta + 4) % 4
    }
}
