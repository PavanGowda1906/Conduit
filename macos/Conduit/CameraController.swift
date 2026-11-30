import Foundation
import ConduitScrcpy

/// Phone camera preview through scrcpy (`--video-source=camera`) that stays upright.
///
/// In Auto orientation it reads the sensor mounting (`get_camera_sensors`) and asks the phone to
/// watch its physical orientation (`set_camera_orientation_watch(true)`), which works with
/// Auto-Rotate off. When the phone reports a new quadrant the preview is stopped with
/// `stopAndWait` (so the camera is really released) and relaunched with the new
/// `--capture-orientation`. Watching is switched off as soon as the preview ends, the mode goes
/// manual, or the tunnel drops (the phone stops it on its side too).
@MainActor
final class CameraController {
    enum OrientationMode: Equatable {
        case auto
        /// "0", "90", "180" or "270".
        case manual(String)
    }

    private(set) var isRunning = false
    private(set) var statusLine = ""
    private(set) var facing: ScrcpyCameraFacing = .back
    private(set) var orientationMode: OrientationMode = .auto
    var aspectRatio: ScrcpyCameraAspectRatio? { didSet { optionsChanged() } }
    var zoom: Double? { didSet { optionsChanged() } }
    var torch = false { didSet { optionsChanged() } }
    var onChange: (() -> Void)?

    private let manager: ScrcpySessionManager
    private var client: ConduitClient?
    private var subscription: CameraOrientationSubscription?
    private var tunnelActive = false
    private var watching = false
    private var sensors: CameraSensors?
    private(set) var physicalDeg: UInt16 = 0
    /// Options of the scrcpy process that is running right now.
    private var launched: ScrcpyCameraOptions?
    private var reconcileTask: Task<Void, Never>?
    private var orientationDebounceTask: Task<Void, Never>?

    private static let orientationDebounce: Duration = .milliseconds(500)
    /// Caps high-MP camera sensors (e.g. 4080×3060 / 3264×2448) to 1920px so MediaCodec/VideoToolbox
    /// stays on 16/32-aligned frames without encoder retries or torn first frames.
    private static let defaultMaxSize = 1920

    /// Typical phone mounting, used until (or if) the phone answers `camera.sensors`.
    private static let fallbackSensors = CameraSensors(backOrientation: 90, frontOrientation: 270, hasBack: true, hasFront: true)

    /// Forwards Rust callbacks (background thread) to the main actor in FIFO order.
    private final class Bridge: CameraOrientationListener, @unchecked Sendable {
        let forward: @Sendable (CameraOrientationUpdate) -> Void
        init(_ forward: @escaping @Sendable (CameraOrientationUpdate) -> Void) { self.forward = forward }
        func onOrientation(update: CameraOrientationUpdate) { forward(update) }
    }

    init(manager: ScrcpySessionManager) {
        self.manager = manager
    }

    func attach(_ client: ConduitClient) {
        subscription?.cancel()
        self.client = client
        subscription = client.subscribeCameraOrientation(listener: Bridge { [weak self] update in
            DispatchQueue.main.async {
                MainActor.assumeIsolated { self?.handle(update) }
            }
        })
    }

    func connectionChanged(active: Bool) {
        guard active != tunnelActive else { return }
        tunnelActive = active
        if !active {
            // The phone unregisters its listener when the session closes.
            watching = false
            return
        }
        guard isRunning else { return }
        Task {
            await prepare()
            scheduleReconcile()
        }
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
        onChange?()
        Task {
            await disableWatch()
            scheduleReconcile()
        }
    }

    func switchLens() {
        setFacing(facing.toggled)
    }

    func setFacing(_ next: ScrcpyCameraFacing) {
        guard next != facing else { return }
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
        guard mode != orientationMode else { return }
        orientationMode = mode
        onChange?()
        guard isRunning else { return }
        Task {
            if mode == .auto { await enableWatch() } else { await disableWatch() }
            scheduleReconcile()
        }
    }

    /// The camera scrcpy process ended on its own (window closed, device gone, camera error).
    func sessionEnded(status: Int32, message: String?) {
        launched = nil
        guard isRunning else { return }
        isRunning = false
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
        if sensors == nil, tunnelActive, let client {
            sensors = try? await client.getCameraSensors()
        }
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

    private func desiredOptions() -> ScrcpyCameraOptions {
        let orientation: String
        switch orientationMode {
        case .manual(let v):
            orientation = v
        case .auto:
            let s = sensors ?? Self.fallbackSensors
            let isFront = facing == .front
            orientation = computeCameraCaptureOrientation(
                isFront: isFront,
                sensorDeg: isFront ? s.frontOrientation : s.backOrientation,
                physicalDeg: physicalDeg
            )
        }
        return ScrcpyCameraOptions(facing: facing, aspectRatio: aspectRatio, maxSize: Self.defaultMaxSize,
                                   zoom: zoom, torch: torch && facing == .back, captureOrientation: orientation)
    }

    // MARK: Process reconciliation

    /// Brings the scrcpy process in line with the desired options. Only one loop runs at a time;
    /// changes that arrive while it relaunches are picked up on its next pass, so a burst of
    /// rotations collapses into a single relaunch.
    private func scheduleReconcile() {
        guard reconcileTask == nil else { return }
        reconcileTask = Task { [weak self] in
            await self?.reconcileLoop()
            self?.reconcileTask = nil
        }
    }

    private func reconcileLoop() async {
        while true {
            let want = isRunning ? desiredOptions() : nil
            if want == launched && (want == nil || manager.isRunning(.camera)) {
                if want != nil, statusLine.hasPrefix("Starting") || statusLine.hasPrefix("Rotating") {
                    statusLine = ""
                    onChange?()
                }
                return
            }
            if launched != nil || manager.isRunning(.camera) {
                if want != nil {
                    statusLine = "Rotating phone camera…"
                    onChange?()
                }
                // Wait for the real exit so the phone camera is free (no CAMERA_IN_USE on relaunch).
                await manager.stopAndWait(sessionKey: .camera)
                launched = nil
            }
            guard let want, isRunning else { continue }
            do {
                try await manager.start(.camera, config: ScrcpyConfig(mode: .camera(want), windowTitle: "Conduit — Phone Camera"))
                launched = want
            } catch {
                isRunning = false
                statusLine = error.localizedDescription
                onChange?()
                await disableWatch()
                return
            }
        }
    }
}
