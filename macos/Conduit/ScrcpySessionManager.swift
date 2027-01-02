import AppKit
import ConduitHelpers
import ConduitScrcpy
import Foundation
import os

/// Independent scrcpy sessions (screen mirror, PC Mode, camera preview, one window per app, sound alone).
/// Each key owns at most one process, so stopping the camera never touches the screen mirror.
enum ScrcpySessionKey: Hashable, Sendable {
    case screen
    case desktop
    case camera
    case app(String)
    /// The phone's sound without a window (`PhoneSoundController`).
    case sound
}

/// What `TrueMouseHelper` needs to know of a window.
struct ScrcpyMouseWindow {
    /// 0: the phone's own screen.
    let display: Int
    let serial: String
    let gate: String
    let exit: ProcessExitSignal
}

/// One-shot exit signal that any number of tasks can await with a timeout. Completed from the
/// `Process.terminationHandler` (a background thread).
final class ProcessExitSignal: @unchecked Sendable {
    private let lock = NSLock()
    private var status: Int32?
    private var waiters: [UUID: CheckedContinuation<Bool, Never>] = [:]

    var exitStatus: Int32? {
        lock.lock()
        defer { lock.unlock() }
        return status
    }

    func complete(_ s: Int32) {
        lock.lock()
        status = s
        let pending = waiters
        waiters = [:]
        lock.unlock()
        pending.values.forEach { $0.resume(returning: true) }
    }

    /// `true` once the process has exited, `false` if `timeout` elapsed first.
    func wait(timeout: Duration) async -> Bool {
        let id = UUID()
        return await withCheckedContinuation { (cont: CheckedContinuation<Bool, Never>) in
            lock.lock()
            if status != nil {
                lock.unlock()
                cont.resume(returning: true)
                return
            }
            waiters[id] = cont
            lock.unlock()
            Task.detached { [weak self] in
                try? await Task.sleep(for: timeout)
                self?.expire(id)
            }
        }
    }

    private func expire(_ id: UUID) {
        lock.lock()
        let c = waiters.removeValue(forKey: id)
        lock.unlock()
        c?.resume(returning: false)
    }
}

/// Keeps the last few KiB of scrcpy's stderr in memory to explain a failed launch. scrcpy logs
/// device and codec state only; nothing here is written to disk.
final class OutputTail: @unchecked Sendable {
    private let lock = NSLock()
    private var data = Data()
    private let limit = 4096

    func append(_ chunk: Data) {
        lock.lock()
        data.append(chunk)
        if data.count > limit { data.removeFirst(data.count - limit) }
        lock.unlock()
    }

    private var text: String {
        lock.lock()
        defer { lock.unlock() }
        return String(decoding: data, as: UTF8.self)
    }

    var lines: [String] { text.split(whereSeparator: \.isNewline).map(String.init) }

    /// Last `ERROR:` line if any, otherwise the last non-empty line (the bundled client's icon
    /// warnings are ignored).
    var summary: String? { ScrcpyLog.summary(of: text) }
}

/// Finds scrcpy's `New display: WxH/dpi (id=N)` line in its stdout / stderr. Only that one parsed
/// value is kept; every other line is dropped as soon as it is scanned.
final class DisplayLineWatcher: @unchecked Sendable {
    private let lock = NSLock()
    private var scanners: [Int: ScrcpyLineScanner] = [:]
    private var found: VirtualDisplayInfo?

    var display: VirtualDisplayInfo? {
        lock.lock()
        defer { lock.unlock() }
        return found
    }

    /// Returns the display the first time its line appears on any stream.
    func feed(_ chunk: Data, stream: Int) -> VirtualDisplayInfo? {
        lock.lock()
        defer { lock.unlock() }
        guard found == nil else { return nil }
        var scanner = scanners[stream] ?? ScrcpyLineScanner()
        let lines = scanner.feed(chunk)
        scanners[stream] = scanner
        for line in lines {
            if let info = VirtualDisplayInfo.parse(line: line) {
                found = info
                scanners = [:]
                return info
            }
        }
        return nil
    }
}

/// Finds the lines Conduit acts on (`ScrcpyNotice`) for as long as scrcpy runs; every other line is
/// dropped.
final class NoticeLineWatcher: @unchecked Sendable {
    private let lock = NSLock()
    private var scanners: [Int: ScrcpyLineScanner] = [:]

    func feed(_ chunk: Data, stream: Int) -> [ScrcpyNotice] {
        lock.lock()
        defer { lock.unlock() }
        return scanners[stream, default: ScrcpyLineScanner()].feed(chunk).compactMap(ScrcpyNotice.parse(line:))
    }
}

/// A launched scrcpy process. `Process` is only touched for `terminate()` / `isRunning`.
final class ScrcpyProcess: @unchecked Sendable {
    let process: Process
    let exit = ProcessExitSignal()
    let stderrTail = OutputTail()
    let displayWatcher = DisplayLineWatcher()
    let noticeWatcher = NoticeLineWatcher()

    init(process: Process) { self.process = process }

    var pid: pid_t { process.processIdentifier }
}

@MainActor
final class ScrcpySessionManager {
    enum LaunchError: Error, LocalizedError {
        case scrcpyNotFound
        case invalidConfig(ScrcpyConfigError)
        case spawnFailed(String)
        /// That key still runs or is still starting (R-36): the start did nothing.
        case alreadyRunning
        /// The phone's Android can't do this (`ScrcpyNeeds`).
        case phoneTooOld(String)

        var errorDescription: String? {
            switch self {
            case .alreadyRunning: return "scrcpy is still running from an earlier start. Stop it and try again."
            case .scrcpyNotFound: return "scrcpy not found (brew install scrcpy)"
            case .invalidConfig(let e): return "Invalid scrcpy settings (\(e))"
            case .spawnFailed(let m): return "Could not start scrcpy: \(m)"
            case .phoneTooOld(let m): return m
            }
        }
    }

    /// Called on the main actor when a session ends without `stop`/`stopAndWait` (window closed,
    /// device unplugged, launch error), with scrcpy's exit status and last error line.
    var onUnexpectedExit: ((ScrcpySessionKey, Int32, String?) -> Void)?
    var onChange: (() -> Void)?
    /// A session with `--record` has exited, whoever ended it, with scrcpy's exit status (or the signal) and last
    /// error line. The camera follows its own.
    var onRecordingClosed: ((ScrcpySessionKey, Int32, String?) -> Void)?
    /// scrcpy's server switched the phone's panel (`true`: on), in the order it logged it.
    var onPanelReport: ((ScrcpySessionKey, Bool) -> Void)?
    /// The phone takes no clicks and keys from this window. Once for each.
    var onInputRefused: (() -> Void)?
    /// The mirrored picture was double-clicked. The click itself has already gone to the phone.
    var onDoubleClick: ((ScrcpySessionKey) -> Void)?
    /// The session starts again with Android's own video encoder: its virtual display is gone and
    /// the next one is reported like the first.
    var onRestart: ((ScrcpySessionKey) -> Void)?
    /// The Android API level of the phone in use, while it is known.
    var phoneSdk: () -> Int? = { nil }
    /// Game Mode and controllers for a window that starts (`GameModeController`).
    var inputFor: (ScrcpyMode) -> ScrcpyInput = { _ in ScrcpyInput() }
    /// A window opened with these.
    var onStarted: ((ScrcpySessionKey, ScrcpyInput) -> Void)?
    /// The phone allowed none of these devices. The window starts again without them if `inputFor` then says so.
    var onDevicesRefused: ((ScrcpySessionKey, ScrcpyInput) -> Void)?
    /// Whether a Mirror or PC Mode that starts counts its pictures, and the count of each second (`StreamMeterController`).
    var reportsFrames: () -> Bool = { false }
    var onFrames: ((ScrcpySessionKey, Int) -> Void)?
    /// Whether a Mirror that starts says once a second how late its pictures come, and what it says
    /// (`LinkQualityController`).
    var wantsPictureDelay: () -> Bool = { false }
    var onPictureDelay: ((ScrcpySessionKey, _ ms: Int) -> Void)?
    var reportsPictureDelay: Bool { scrcpyExecutable?.reportsPictureDelay ?? false }
    /// A window whose client can send the mouse to the helper on the phone, once its display is known
    /// (`TrueMouseController`).
    var onMouseWindow: ((ScrcpySessionKey, ScrcpyMouseWindow) -> Void)?
    var onTrueMouseStuck: ((ScrcpySessionKey) -> Void)?
    /// A click on the Mirror's picture woke the phone.
    var onWokePhone: (() -> Void)?
    /// A paste or drop on a window that Conduit has to bring to the phone (`HandOverController`).
    var onHandOver: ((ScrcpySessionKey, ScrcpyNotice) -> Void)?
    var sendsTrueMouse: Bool { scrcpyExecutable?.sendsTrueMouse ?? false }
    /// The client's answer to `setGameMode`.
    var onGameMode: ((ScrcpySessionKey, _ on: Bool) -> Void)?
    private static let log = Logger(subsystem: "com.conduit.mac", category: "scrcpy")
    /// The last failed Mirror / Camera / PC Mode session, shown on Mirror. App Windows
    /// report their own failures in the Apps tab (`AppWindowController`), the sound on Home.
    private(set) var lastError: String?

    var screenOptions = savedChoices.options {
        didSet { saveChoices() }
    }
    var selectedPreset: ScrcpyQualityPreset? = savedChoices.preset {
        didSet { saveChoices() }
    }

    private static var savedChoices: SavedMirrorChoices {
        SavedMirrorChoices(saved: UserDefaults.standard.dictionary(forKey: DefaultsKey.mirrorOptions.rawValue))
    }

    private func saveChoices() {
        UserDefaults.standard.set(SavedMirrorChoices(preset: selectedPreset, options: screenOptions).saved,
                                  forKey: DefaultsKey.mirrorOptions.rawValue)
        onChange?()
    }

    private struct Session {
        let process: ScrcpyProcess
        var stopping = false
        /// Launched with `--record`: every stop path finalizes the file first (SIGINT).
        var isRecording = false
        /// Runs over the encrypted Wi-Fi ADB bridge (not USB).
        var overBridge = false
        var forwardsPhoneSound = false
        /// Opened without the phone's sound, which has a stream of its own.
        var leavesSoundToStream = false
        /// What was asked for, to start once more with Android's own encoder (`SoftwareEncoder`).
        var requested: ScrcpyConfig
        var onDisplay: ((VirtualDisplayInfo) -> Void)?
        var startedAt = ProcessInfo.processInfo.systemUptime
        var encoderFailures = 0
        var usesSoftwareEncoder = false
        var avoidsOpus = false
        var input = ScrcpyInput()
        /// How far the view was turned, clockwise.
        var quarterTurns = 0
        /// The phone has a keyboard of this window's (UHID), so it allows such devices.
        var hasPluggedInKeyboard = false
        /// Switched on while it ran, as the client answered.
        var isInGameMode = false
        /// The user knows that this phone takes no clicks.
        var saidInputRefused = false
        /// Where its client looks for the pipe to the mouse helper, and the phone it runs on.
        var mouse: (gate: String, serial: String)?
        /// Where its client looks for what the phone shows (`PhoneFront`).
        var front: String?
        /// What `TrackpadPage` says about it.
        var page: URL?
    }

    /// How a session stopped by `stopAndWait` ended.
    enum StopOutcome: Equatable, Sendable {
        /// Nothing ran under the key.
        case notRunning
        /// scrcpy exited on SIGINT or SIGTERM, so a recording was finalized.
        case exited
        /// It needed SIGKILL; a recording may be unplayable (MP4) or cut short (MKV).
        case killed
    }

    /// Time a recording gets after SIGINT to flush the muxer and write the MP4 index (`moov`)
    /// before SIGTERM, then SIGKILL. The bundled client on the V2437 needs about 0.5 s.
    static let recordingFinalizeTimeout: Duration = .seconds(3)

    private var sessions: [ScrcpySessionKey: Session] = [:]
    /// What `setPhoneFront` said last, and to which session.
    private var toldFront: (path: String, front: PhoneFront)?
    /// Keys whose process is being spawned; `true` once a stop was requested meanwhile.
    private var launching: [ScrcpySessionKey: Bool] = [:]
    private var launchingOverBridge: Set<ScrcpySessionKey> = []
    private var launchingWithSound: Set<ScrcpySessionKey> = []
    private var launchingBesideStream: Set<ScrcpySessionKey> = []
    /// A client from elsewhere copies its server to the same file on the phone for every session, and removes it
    /// up to 1.4 s later: two that start together fail 3 times in 6. Ours has a file for each.
    private var sweeping: Task<Void, Never>?
    private lazy var spacing = LaunchSpacing(gap: scrcpyExecutable?.hasServerFilePerSession == true ? 0 : 2)
    /// The bridge runs over network cables on both ends (see `ScrcpyRouteTuning.Route.cable`).
    var bridgeIsWired: () -> Bool = { false }
    /// The bridge leaves this Mac by network cable, whatever the phone is on: only a name for it.
    var bridgeLeavesByCable: () -> Bool = { false }
    /// The phone's sound has, or is about to get, a stream of its own: windows then open without it.
    var soundHasItsOwnStream: () -> Bool = { false }
    /// Called once per launch when scrcpy reports its virtual display (`--new-display` sessions).
    private var displayHandlers: [ScrcpySessionKey: (VirtualDisplayInfo) -> Void] = [:]

    struct ScrcpyExecutable {
        let path: String
        /// True for the bundled client built with runtime display-rotation signals.
        let supportsRuntimeRotation: Bool
        /// True when the bundled client also has `scrcpy-screen-power.patch` (SIGTTIN / SIGTTOU).
        /// Checked in the binary itself: an older client would be *stopped* by SIGTTIN.
        var supportsScreenPower: Bool = false
        /// True when it also has `scrcpy-double-click.patch`, checked the same way.
        var reportsDoubleClick: Bool = false
        /// True when it also has `scrcpy-session-server.patch`.
        var hasServerFilePerSession: Bool = false
        /// True when it also has `scrcpy-picture-delay.patch`.
        var reportsPictureDelay: Bool = false
        /// True when it also has `scrcpy-game-mode.patch`.
        var switchesGameMode: Bool = false
        /// True when it also has `scrcpy-true-mouse.patch`.
        var sendsTrueMouse: Bool = false
        /// True when it also has `scrcpy-home-click.patch`.
        var keepsHomeClicks: Bool = false
        /// True when it also has `scrcpy-hand-over.patch`.
        var reportsDrops: Bool = false
        /// True when it also has `scrcpy-trackpad.patch`.
        var followsTrackpad: Bool = false
    }

    private let scrcpyExecutable: ScrcpyExecutable? = ScrcpySessionManager.locateScrcpy()
    /// Where every client looks at a paste (`HandOver.variable`).
    let handOverMark = FileManager.default.temporaryDirectory.appendingPathComponent("conduit-hand-over-\(UUID().uuidString)")
    var scrcpyPath: String? { scrcpyExecutable?.path }
    /// Whether the running scrcpy can rotate its camera window without a relaunch.
    var supportsRuntimeRotation: Bool { scrcpyExecutable?.supportsRuntimeRotation ?? false }
    private let scrcpyServerPath: String? = ScrcpySessionManager.locateServer()
    let adbPath: String? = TunnelModel.locateADB()

    /// Grace period after exit so the phone's camera HAL is released before a relaunch.
    private static let settleDelay: Duration = .milliseconds(600)

    static func locateScrcpy() -> ScrcpyExecutable? {
        // The user's own: none of what only the bundled one can do is assumed.
        if let custom = ToolPath.scrcpy.custom() { return ScrcpyExecutable(path: custom, supportsRuntimeRotation: false) }
        if let bundled = Bundle.main.url(forResource: "scrcpy-conduit", withExtension: nil),
           FileManager.default.isExecutableFile(atPath: bundled.path) {
            let binary = try? Data(contentsOf: bundled, options: .mappedIfSafe)
            func has(_ text: String) -> Bool { binary?.range(of: Data(text.utf8)) != nil }
            return ScrcpyExecutable(path: bundled.path, supportsRuntimeRotation: true,
                                    supportsScreenPower: has("Screen power request ignored"),
                                    reportsDoubleClick: has(ScrcpyNotice.doubleClickMarker),
                                    hasServerFilePerSession: has("/data/local/tmp/conduit-scrcpy-"),
                                    reportsPictureDelay: has(ScrcpyNotice.pictureDelayVariable),
                                    switchesGameMode: has(ScrcpyNotice.gameModeMarker),
                                    sendsTrueMouse: has(TrueMouseCommand.variable),
                                    keepsHomeClicks: has(PhoneFront.variable),
                                    reportsDrops: has(HandOver.variable),
                                    followsTrackpad: has(TrackpadPage.variable))
        }
        let candidates = ["/opt/homebrew/bin/scrcpy", "/usr/local/bin/scrcpy", "/opt/local/bin/scrcpy",
                          NSHomeDirectory() + "/.local/bin/scrcpy"]
        guard let path = candidates.first(where: { FileManager.default.isExecutableFile(atPath: $0) }) else {
            return nil
        }
        return ScrcpyExecutable(path: path, supportsRuntimeRotation: false)
    }

    /// The server jar matching `locateScrcpy()`. The bundled client has no compiled-in install
    /// prefix, so it relies on `SCRCPY_SERVER_PATH`.
    static func locateServer() -> String? {
        // The user's own scrcpy only works with the server it came with (nil: it knows where that is).
        if let custom = ToolPath.scrcpy.custom() { return server(besides: custom) }
        if let bundled = Bundle.main.url(forResource: "scrcpy-server", withExtension: nil),
           FileManager.default.fileExists(atPath: bundled.path) {
            return bundled.path
        }
        let candidates = ["/opt/homebrew/share/scrcpy/scrcpy-server",
                          "/usr/local/share/scrcpy/scrcpy-server",
                          "/opt/local/share/scrcpy/scrcpy-server"]
        if let path = candidates.first(where: { FileManager.default.fileExists(atPath: $0) }) {
            return path
        }
        return locateScrcpy().flatMap { server(besides: $0.path) }
    }

    private static func server(besides scrcpy: String) -> String? {
        let resolved = URL(fileURLWithPath: scrcpy).resolvingSymlinksInPath()
        let prefix = resolved.deletingLastPathComponent().deletingLastPathComponent()
        let path = prefix.appendingPathComponent("share/scrcpy/scrcpy-server").path
        return FileManager.default.fileExists(atPath: path) ? path : nil
    }

    var isAvailable: Bool { scrcpyPath != nil }

    /// Running (or being launched) and not being stopped.
    func isRunning(_ key: ScrcpySessionKey) -> Bool {
        if let cancelled = launching[key] { return !cancelled }
        guard let s = sessions[key] else { return false }
        return !s.stopping
    }

    /// Any scrcpy window is open or opening: activity for Wireless scrcpy's idle auto-disarm.
    var hasActiveSessions: Bool {
        launching.values.contains(false) || sessions.values.contains { !$0.stopping }
    }

    /// A window of the phone is open or opening. Sound alone is none.
    var hasOpenWindows: Bool {
        launching.contains { $0.key != .sound && !$0.value } || sessions.contains { $0.key != .sound && !$0.value.stopping }
    }

    /// Ends every session and waits for each one (another phone is about to be used).
    func stopAllAndWait() async {
        for key in Set(sessions.keys).union(launching.keys) { await stopAndWait(sessionKey: key) }
    }

    /// A Mirror, PC Mode, App Window or Camera session streams over the Wi-Fi bridge (or one
    /// is launching there). The tunnel must not switch routes under it.
    var hasBridgeSessions: Bool {
        !launchingOverBridge.isEmpty || sessions.values.contains { $0.overBridge && !$0.stopping }
    }

    /// An open phone window (or one that is opening) plays the phone's sound.
    var isPhoneSoundCarried: Bool {
        launchingWithSound.contains { $0 != .sound && launching[$0] == false }
            || sessions.contains { $0.key != .sound && $0.value.forwardsPhoneSound && !$0.value.stopping }
    }

    /// An open phone window (or one that is opening) leaves the phone's sound to a stream of its own.
    var isPhoneSoundWanted: Bool {
        launchingBesideStream.contains { launching[$0] == false }
            || sessions.values.contains { $0.leavesSoundToStream && !$0.stopping }
    }

    /// Process id of a running session; `nil` while it is launching, stopping or gone.
    func pid(for key: ScrcpySessionKey) -> pid_t? {
        guard launching[key] == nil, let s = sessions[key], !s.stopping, s.process.process.isRunning else { return nil }
        return s.process.pid
    }

    /// The phone a running session shows.
    func serial(for key: ScrcpySessionKey) -> String? {
        guard let s = sessions[key], !s.stopping else { return nil }
        return s.requested.serial
    }

    /// The virtual display scrcpy reported for a `--new-display` session (Flex Display mirror,
    /// PC Mode); nil while it mirrors the phone's own screen.
    func virtualDisplay(for key: ScrcpySessionKey) -> VirtualDisplayInfo? {
        guard let s = sessions[key], !s.stopping else { return nil }
        return s.process.displayWatcher.display
    }

    /// Rotates the live camera preview in place. `steps` is signed (positive is clockwise).
    /// Returns false when the running scrcpy is not the patched bundled client.
    @discardableResult
    func rotateCameraDisplay(clockwise steps: Int) -> Bool {
        rotateDisplay(.camera, clockwise: steps)
    }

    /// Turns the phone's own panel off or on while `key` runs, through scrcpy's own display-power
    /// control message (the patched client's SIGTTIN / SIGTTOU): only the panel goes dark and the
    /// phone stays unlocked; the display keeps composing, so the mirror keeps streaming (`cmd
    /// display power-off` stops composition on Android 16: measured 1.9 MB -> 2.4 KB per two
    /// swipes). scrcpy puts the panel back on when it exits. False when not possible.
    /// `true` only means the request was sent; the server's answer arrives in `onPanelReport`.
    @discardableResult
    func setPhonePanel(on: Bool, for key: ScrcpySessionKey = .screen) -> Bool {
        guard canSetPhonePanel(for: key), let session = sessions[key] else { return false }
        return kill(session.process.pid, on ? SIGTTOU : SIGTTIN) == 0
    }

    /// The patched client runs under `key`, so its panel can be switched.
    func canSetPhonePanel(for key: ScrcpySessionKey = .screen) -> Bool {
        guard scrcpyExecutable?.supportsScreenPower == true, let s = sessions[key], !s.stopping else { return false }
        return s.process.process.isRunning
    }

    /// A Mirror runs whose client can switch the panel and reports double-clicks.
    var canReplaceDoubleTap: Bool { scrcpyExecutable?.reportsDoubleClick == true && canSetPhonePanel(for: .screen) }

    /// The same, and it shows the phone's own screen with a client that keeps clicks from the home screen.
    var canWatchHome: Bool { canReplaceDoubleTap && sessions[.screen]?.front != nil && virtualDisplay(for: .screen) == nil }

    /// Tells the Mirror's client what the phone shows. nil: not known, so the phone gets every click.
    func setPhoneFront(_ front: PhoneFront?) {
        let path = sessions[.screen]?.front
        if let told = toldFront, told.path != path || front == nil {
            unlink(told.path)
            toldFront = nil
        }
        guard let path, let front, toldFront?.front != front else { return }
        toldFront = (path, front)
        try? Data([front.mark]).write(to: URL(fileURLWithPath: path), options: .atomic)
    }

    /// Whether the window under `key` can change to a mouse for Game Mode, and back, while it runs. One that
    /// started with it can't: that needs another start.
    func canSwitchGameMode(_ key: ScrcpySessionKey) -> Bool {
        guard scrcpyExecutable?.switchesGameMode == true, let s = sessions[key], !s.stopping else { return false }
        return s.hasPluggedInKeyboard && !s.input.gameMode && s.process.process.isRunning
    }

    func isInGameMode(_ key: ScrcpySessionKey) -> Bool { sessions[key]?.isInGameMode ?? false }

    /// The answer comes in `onGameMode`.
    @discardableResult
    func setGameMode(_ on: Bool, for key: ScrcpySessionKey) -> Bool {
        guard canSwitchGameMode(key), let session = sessions[key] else { return false }
        return kill(session.process.pid, on ? SIGINFO : SIGWINCH) == 0
    }

    /// The exit of the process still held under `key`; nil once it is gone.
    func exitSignal(for key: ScrcpySessionKey) -> ProcessExitSignal? { sessions[key]?.process.exit }

    /// Rotates a running session's window content in place (the patched client's SIGUSR1 /
    /// SIGUSR2). Returns false when the running scrcpy is not the patched bundled client.
    @discardableResult
    func rotateDisplay(_ key: ScrcpySessionKey, clockwise steps: Int) -> Bool {
        guard supportsRuntimeRotation, let plan = RuntimeRotationPlan.plan(clockwise: steps) else { return false }
        guard let session = sessions[key], session.process.process.isRunning else { return false }
        let signal = plan.direction == .clockwise ? SIGUSR1 : SIGUSR2
        let proc = session.process
        guard kill(proc.pid, signal) == 0 else { return false }
        sessions[key]?.quarterTurns += steps
        guard plan.count > 1 else { return true }
        // F-35 (sender): identical pending signals coalesce, so later steps are spaced out
        // (an awaited sleep, never blocking the main actor), and stop if scrcpy is gone.
        Task { @MainActor in
            for _ in 1..<plan.count {
                try? await Task.sleep(for: RuntimeRotationPlan.spacing)
                guard proc.exit.exitStatus == nil else { return }
                _ = kill(proc.pid, signal)
            }
        }
        return true
    }

    /// A folder with the icon of that app's window (`PhoneAppLaunchers`).
    var windowIcon: ((_ package: String) async -> URL?)?

    /// How a stream started now would reach the phone.
    var routeNow: ScrcpyRouteTuning.Route { route(for: AdbTarget.shared.streamingSerial) }

    private func route(for serial: String?) -> ScrcpyRouteTuning.Route {
        ScrcpyRouteTuning.route(forSerial: serial, isBridgeSerial: WirelessScrcpy.isBridgeSerial, wired: bridgeIsWired())
    }

    /// Launches `config` under `key`. Throws `LaunchError.alreadyRunning` when that key already
    /// runs or is starting (stop it first): a silent no-op left callers waiting forever (R-36).
    /// `onDisplay` runs on the main actor when scrcpy reports its virtual display.
    func start(_ key: ScrcpySessionKey, config requested: ScrcpyConfig,
               onDisplay: ((VirtualDisplayInfo) -> Void)? = nil) async throws {
        guard let scrcpyPath else { throw LaunchError.scrcpyNotFound }
        var config = requested
        // Target the Conduit phone explicitly; with another adb device attached scrcpy would
        // otherwise refuse to start ("multiple ADB devices"). USB first, then the Wi-Fi bridge.
        if config.serial == nil { config.serial = AdbTarget.shared.streamingSerial }
        // Over the encrypted bridge: jitter buffer, HID keyboard and a bit rate cap on every stream
        // (ScrcpyRouteTuning, A3). USB is left exactly as configured.
        config = ScrcpyRouteTuning.apply(
            config, route: route(for: config.serial))
        if config.videoEncoder == nil, key != .sound, let phone = SessionSecretStore.roster.inUse?.peerId {
            config.videoEncoder = Self.encoderMemory.name(for: phone, at: Date())
        }
        if Self.phoneLacksOpus { config.avoidsOpus = true }
        config.input = inputFor(config.mode)
        // Only the bundled client is known to have the options and to go with a terminal.
        config.reportsFrames = (key == .screen || key == .desktop) && supportsRuntimeRotation && reportsFrames()
        guard sessions[key] == nil, launching[key] == nil else { throw LaunchError.alreadyRunning }
        let overBridge = config.serial.map(WirelessScrcpy.isBridgeSerial) ?? false
        // Every stream plays all of the phone's sound: a second one would be heard as an echo. Over the
        // bridge the sound always has its own: beside the picture in one connection it stutters more.
        let hadSound = config.forwardsPhoneSound
        if key != .sound, overBridge || soundHasItsOwnStream() { config = config.withoutPhoneSound() }
        let leavesSoundToStream = hadSound && !config.forwardsPhoneSound
        let args: [String]
        do {
            args = try ScrcpyCommandBuilder.arguments(for: config)
        } catch let e as ScrcpyConfigError {
            throw LaunchError.invalidConfig(e)
        }
        if let why = ScrcpyNeeds.problem(config.mode, arguments: args, sdk: phoneSdk()) {
            if Self.reportsGlobally(key) { lastError = why }
            onChange?()
            throw LaunchError.phoneTooOld(why)
        }
        if key != .sound { lastError = nil }
        launching[key] = false
        if config.forwardsPhoneSound { launchingWithSound.insert(key) }
        defer { launchingWithSound.remove(key) }
        if leavesSoundToStream { launchingBesideStream.insert(key) }
        defer { launchingBesideStream.remove(key) }
        if overBridge { launchingOverBridge.insert(key) }
        defer { launchingOverBridge.remove(key) }
        if let onDisplay { displayHandlers[key] = onDisplay } else { displayHandlers[key] = nil }
        let asked = ProcessInfo.processInfo.systemUptime
        let turn = asked + spacing.wait(at: asked)
        onChange?()
        while ProcessInfo.processInfo.systemUptime < turn, launching[key] == false {
            try? await Task.sleep(for: .milliseconds(50))
        }
        var icon: URL?
        if case .app(let package) = key { icon = await windowIcon?(package) }
        // Stopped before it began.
        if launching[key] == true {
            launching[key] = nil
            displayHandlers[key] = nil
            onChange?()
            return
        }
        var env = Self.environment(adbPath: adbPath, serverPath: scrcpyServerPath)
        if let icon { env["SCRCPY_ICON_DIR"] = icon.path }
        if key == .screen, overBridge, reportsPictureDelay, wantsPictureDelay() { env[ScrcpyNotice.pictureDelayVariable] = "1" }
        // Always, so that it can be switched on later. Game Mode has a mouse of its own.
        var mouse: (gate: String, serial: String)?
        if sendsTrueMouse, config.picturesTheWholeDisplay, !config.input.gameMode, let serial = config.serial,
           ScrcpyCommandBuilder.isValidSerial(serial) {
            let gate = TrueMouseHelper.newGate()
            mouse = (gate, serial)
            env[TrueMouseCommand.variable] = gate
        }
        var front: String?
        if key == .screen, case .screen(let options) = config.mode, !options.flexDisplay, scrcpyExecutable?.keepsHomeClicks == true {
            let path = FileManager.default.temporaryDirectory.appendingPathComponent("conduit-front-\(UUID().uuidString)").path
            front = path
            env[PhoneFront.variable] = path
        }
        if key != .camera, key != .sound, scrcpyExecutable?.reportsDrops == true { env[HandOver.variable] = handOverMark.path }
        var page: URL?
        if key != .camera, key != .sound, scrcpyExecutable?.followsTrackpad == true {
            let file = FileManager.default.temporaryDirectory.appendingPathComponent("conduit-page-\(UUID().uuidString)")
            page = file
            env[TrackpadPage.variable] = file.path
        }
        let proc: ScrcpyProcess
        do {
            proc = try await Self.spawn(path: scrcpyPath, arguments: args, environment: env, linesAtOnce: config.reportsFrames, onDisplay: { [weak self] p, info in
                Task { @MainActor in self?.displayReported(key, p, info) }
            }, onNotice: { [weak self] p, notice in
                // The main queue keeps the server's order; separate tasks would not promise it.
                DispatchQueue.main.async {
                    MainActor.assumeIsolated {
                        guard let self, let s = self.sessions[key], s.process === p, !s.stopping else { return }
                        switch notice {
                        case .panel(let on): self.onPanelReport?(key, on)
                        case .doubleClick: self.onDoubleClick?(key)
                        case .encoderFailed: self.encoderFailed(key, p)
                        case .soundEncoderMissing: self.soundEncoderMissing(key, s)
                        case .encoderMissing: if s.usesSoftwareEncoder { Self.forgetSoftwareEncoder() }
                        case .devicesRefused: self.devicesRefused(key, s)
                        case .frames(let count): self.onFrames?(key, count)
                        case .picturesLate(let ms): self.onPictureDelay?(key, ms)
                        case .gameMode(let on):
                            self.sessions[key]?.isInGameMode = on
                            self.onGameMode?(key, on)
                            self.onChange?()
                        case .trueMouseStuck: self.onTrueMouseStuck?(key)
                        case .wokePhone: self.onWokePhone?()
                        case .pasted, .dragged, .dropped: self.onHandOver?(key, notice)
                        case .inputRefused:
                            guard !s.saidInputRefused else { return }
                            self.sessions[key]?.saidInputRefused = true
                            self.onInputRefused?()
                        }
                    }
                }
            }, onExit: { [weak self, page] p in
                if let page { try? FileManager.default.removeItem(at: page) }
                Task { @MainActor in self?.exited(key, p) }
            })
        } catch {
            launching[key] = nil
            displayHandlers[key] = nil
            if Self.reportsGlobally(key) { lastError = error.localizedDescription }
            onChange?()
            throw error
        }
        sweepLeftovers(serial: config.serial)
        let cancelled = launching.removeValue(forKey: key) ?? false
        let recording = config.recordPath != nil
        sessions[key] = Session(process: proc, stopping: cancelled, isRecording: recording, overBridge: overBridge,
                                forwardsPhoneSound: config.forwardsPhoneSound, leavesSoundToStream: leavesSoundToStream,
                                requested: requested, onDisplay: onDisplay, usesSoftwareEncoder: config.videoEncoder != nil,
                                avoidsOpus: config.avoidsOpus,
                                input: config.input, quarterTurns: config.quarterTurns,
                                hasPluggedInKeyboard: args.contains("--keyboard=\(ScrcpyKeyboardMode.uhid.rawValue)"),
                                mouse: mouse, front: front, page: page)
        // F-56: scrcpy may have exited before this registration; its exit callback then found no
        // session and did nothing, which left a zombie entry. Settle it now.
        if proc.exit.exitStatus != nil {
            exited(key, proc)
            onChange?()
            return
        }
        // The display line may already have been scanned before the session was registered.
        if !cancelled, let info = proc.displayWatcher.display { displayReported(key, proc, info) }
        // A stop request arrived while spawning: honour it now.
        if cancelled {
            if recording { finalizeInBackground(proc) } else { proc.process.terminate() }
        } else if key != .sound {
            onStarted?(key, config.input)
            if case .screen(let o) = config.mode, !o.flexDisplay {
                offerMouse(key, display: 0)
                measurePhone(key, serial: config.serial)
            }
            let pid = proc.pid
            Task { @MainActor in
                try? await Task.sleep(for: .milliseconds(350))
                Self.bringToFront(pid)
            }
        }
        onChange?()
    }

    func bringToFront(_ key: ScrcpySessionKey) {
        if let pid = pid(for: key) { Self.bringToFront(pid) }
    }

    private static func bringToFront(_ pid: pid_t) {
        guard let app = NSRunningApplication(processIdentifier: pid) else { return }
        if #available(macOS 14.0, *) {
            app.activate()
        } else {
            app.activate(options: .activateIgnoringOtherApps)
        }
    }

    /// Some seconds after a start, so that it never takes time from one.
    private func sweepLeftovers(serial: String?) {
        guard let adbPath, let serial, ScrcpyCommandBuilder.isValidSerial(serial) else { return }
        sweeping?.cancel()
        sweeping = Task.detached(priority: .background) {
            try? await Task.sleep(for: .seconds(10))
            guard !Task.isCancelled else { return }
            _ = await ProcessRunner.run(adbPath, ["-s", serial, "shell", LeftoverServerFiles.sweep], options: .init(timeout: 10))
        }
    }

    // MARK: The same window again

    /// What a running session was asked for, and how its view is turned by now; nil while it starts or stops.
    func requested(for key: ScrcpySessionKey) -> ScrcpyConfig? {
        guard launching[key] == nil, let s = sessions[key], !s.stopping else { return nil }
        var config = s.requested
        config.quarterTurns = s.quarterTurns
        return config
    }

    /// Whether a running session comes over the Wi-Fi bridge; nil when there is none.
    func isOverBridge(_ key: ScrcpySessionKey) -> Bool? {
        guard let s = sessions[key], !s.stopping else { return nil }
        return s.overBridge
    }

    /// Closes a window and opens it again with other settings. The key stays taken, so for everyone else it
    /// never closed; a display made for it does end, with the apps on it. False when nothing runs under the
    /// key, it was stopped meanwhile, or the start failed (reported like a session that ended by itself).
    @discardableResult
    func restart(_ key: ScrcpySessionKey, _ change: (inout ScrcpyConfig) -> Void) async -> Bool {
        guard var config = requested(for: key), var s = sessions[key] else { return false }
        change(&config)
        s.stopping = true
        sessions[key] = s
        launching[key] = false
        if s.overBridge { launchingOverBridge.insert(key) }
        if s.forwardsPhoneSound { launchingWithSound.insert(key) }
        if s.leavesSoundToStream { launchingBesideStream.insert(key) }
        onRestart?(key)
        onChange?()
        _ = await Self.end(s.process, recording: s.isRecording, timeout: .seconds(2))
        // scrcpy's cleanup on the phone lights the panel: a new session's "off" has to come after it.
        try? await Task.sleep(for: Self.settleDelay)
        if sessions[key]?.process === s.process { sessions[key] = nil }
        launchingOverBridge.remove(key)
        launchingWithSound.remove(key)
        launchingBesideStream.remove(key)
        guard launching.removeValue(forKey: key) == false else {
            onChange?()
            return false
        }
        do {
            try await start(key, config: config, onDisplay: s.onDisplay)
            return isRunning(key)
        } catch {
            giveUp(key, error.localizedDescription)
            return false
        }
    }

    /// scrcpy ends when the phone refuses one: the window is worth more.
    private func devicesRefused(_ key: ScrcpySessionKey, _ s: Session) {
        guard s.input != ScrcpyInput() else { return }
        onDevicesRefused?(key, s.input)
        guard !s.isRecording, inputFor(s.requested.mode) == ScrcpyInput() else { return }
        Task { await restart(key) { _ in } }
    }

    // MARK: A phone whose video chip does not work

    private static var encoderMemory: SoftwareEncoderMemory {
        get { SoftwareEncoderMemory(data: UserDefaults.standard.data(forKey: DefaultsKey.mirrorSoftwareEncoder.rawValue)) }
        set { UserDefaults.standard.set(newValue.data, forKey: DefaultsKey.mirrorSoftwareEncoder.rawValue) }
    }

    private static func forgetSoftwareEncoder() {
        if let phone = SessionSecretStore.roster.inUse?.peerId { encoderMemory.forget(phone) }
    }

    private func encoderFailed(_ key: ScrcpySessionKey, _ proc: ScrcpyProcess) {
        guard var s = sessions[key], s.process === proc, !s.stopping else { return }
        s.encoderFailures += 1
        sessions[key] = s
        guard SoftwareEncoder.shouldTakeOver(
            failures: s.encoderFailures, secondsSinceStart: ProcessInfo.processInfo.systemUptime - s.startedAt,
            alreadyUsed: s.usesSoftwareEncoder, isRecording: s.isRecording) else { return }
        // Stopped at once: every further try restarts the phone's media service. The key stays taken.
        s.stopping = true
        sessions[key] = s
        launching[key] = false
        onRestart?(key)
        onChange?()
        Task { await startWithSoftwareEncoder(key, after: s) }
    }

    /// A phone without an Opus encoder was here. The other ways work with every phone, so nobody needs to
    /// find that out twice.
    private static var phoneLacksOpus = false

    /// The server is about to end because of it: once more, without Opus.
    private func soundEncoderMissing(_ key: ScrcpySessionKey, _ session: Session) {
        guard !session.avoidsOpus else { return }
        Self.phoneLacksOpus = true
        Self.log.notice("this phone has no Opus encoder; going on without it")
        sessions[key]?.stopping = true
        launching[key] = false
        onRestart?(key)
        onChange?()
        Task {
            _ = await Self.end(session.process, recording: false, timeout: .seconds(2))
            if sessions[key]?.process === session.process { sessions[key] = nil }
            guard launching.removeValue(forKey: key) == false else {
                onChange?()
                return
            }
            do {
                try await start(key, config: session.requested, onDisplay: session.onDisplay)
            } catch {
                giveUp(key, error.localizedDescription)
            }
        }
    }

    private func startWithSoftwareEncoder(_ key: ScrcpySessionKey, after failed: Session) async {
        _ = await Self.end(failed.process, recording: false, timeout: .seconds(2))
        if sessions[key]?.process === failed.process { sessions[key] = nil }
        let phone = SessionSecretStore.roster.inUse?.peerId
        let name = await listedSoftwareEncoder(serial: failed.requested.serial ?? AdbTarget.shared.streamingSerial)
        let stopped = launching.removeValue(forKey: key) ?? true
        guard !stopped, phone == SessionSecretStore.roster.inUse?.peerId else {
            onChange?()
            return
        }
        Self.log.notice("video encoder failed twice; Android's own encoder \(name == nil ? "not found" : "takes over", privacy: .public)")
        guard let name else { return giveUp(key, "This phone's video encoder doesn't work, and Android's own isn't there either.") }
        var config = failed.requested
        config.videoEncoder = name
        do {
            try await start(key, config: config, onDisplay: failed.onDisplay)
            if let phone { Self.encoderMemory.remember(name, for: phone, at: Date()) }
        } catch {
            giveUp(key, error.localizedDescription)
        }
    }

    private func giveUp(_ key: ScrcpySessionKey, _ message: String) {
        if Self.reportsGlobally(key) { lastError = message }
        onUnexpectedExit?(key, 1, message)
        onChange?()
    }

    private func listedSoftwareEncoder(serial: String?) async -> String? {
        guard let scrcpyPath, let serial, ScrcpyCommandBuilder.isValidSerial(serial) else { return nil }
        // It copies the server to the phone like any other start.
        let wait = spacing.wait(at: ProcessInfo.processInfo.systemUptime)
        try? await Task.sleep(for: .seconds(wait))
        let env = Self.environment(adbPath: adbPath, serverPath: scrcpyServerPath)
        let r = await ProcessRunner.run(scrcpyPath, ["--serial=\(serial)", "--list-encoders"],
                                        options: .init(timeout: 10, outputLimit: 64 * 1024, mergeStderr: true, environment: env))
        return r.flatMap { SoftwareEncoder.pick(fromListing: $0.outputString) }
    }

    /// Sends SIGTERM (SIGINT first for a recording, see `stopAndWait`) and returns without waiting.
    func stop(_ key: ScrcpySessionKey) {
        displayHandlers[key] = nil
        if launching[key] != nil {
            if launching.callOff(key) { onChange?() }
            return
        }
        guard var s = sessions[key], !s.stopping else { return }
        s.stopping = true
        sessions[key] = s
        if s.process.process.isRunning {
            if s.isRecording { finalizeInBackground(s.process) } else { s.process.process.terminate() }
        }
        onChange?()
    }

    /// Stops the session and returns only after the process has actually exited, plus a short
    /// settle delay. Use before relaunching the same camera.
    /// - Plain sessions: SIGTERM, then SIGKILL after `timeout`.
    /// - Recording sessions: SIGINT, so scrcpy finalizes the file (`recordingFinalizeTimeout`),
    ///   then SIGTERM for 1 s, then SIGKILL.
    @discardableResult
    func stopAndWait(sessionKey key: ScrcpySessionKey, timeout: Duration = .seconds(2)) async -> StopOutcome {
        displayHandlers[key] = nil
        if launching[key] != nil {
            _ = launching.callOff(key)
            // Let the in-flight spawn register its process, then wait for that one.
            for _ in 0..<40 where launching[key] != nil {
                try? await Task.sleep(for: .milliseconds(50))
            }
        }
        guard var s = sessions[key] else { return .notRunning }
        let proc = s.process
        if !s.stopping {
            s.stopping = true
            sessions[key] = s
            onChange?()
        }
        let outcome = await Self.end(proc, recording: s.isRecording, timeout: timeout)
        try? await Task.sleep(for: Self.settleDelay)
        if sessions[key]?.process === proc { sessions[key] = nil }
        onChange?()
        return outcome
    }

    /// Synchronous best effort: SIGTERM every child, SIGINT for recordings (scrcpy finalizes
    /// the file on its own). App termination first waits for recordings to finish instead
    /// (`CameraRecordingController.finishForTermination`).
    func terminateAllNow() {
        for s in sessions.values where s.process.process.isRunning {
            if s.isRecording { kill(s.process.pid, SIGINT) } else { s.process.process.terminate() }
        }
    }

    private func finalizeInBackground(_ proc: ScrcpyProcess) {
        Task.detached { _ = await Self.end(proc, recording: true, timeout: .seconds(2)) }
    }

    /// Signals `proc` until it exits; see `stopAndWait`.
    nonisolated private static func end(_ proc: ScrcpyProcess, recording: Bool, timeout: Duration) async -> StopOutcome {
        guard proc.exit.exitStatus == nil else { return .exited }
        if recording {
            // scrcpy's Ctrl+C: stops the recorder, writes the trailer (the MP4 `moov` index), exits.
            if proc.process.isRunning { kill(proc.pid, SIGINT) }
            if await proc.exit.wait(timeout: recordingFinalizeTimeout) { return .exited }
            // SIGTERM also reaches SDL's quit handler: one more clean chance.
            if proc.exit.exitStatus == nil { kill(proc.pid, SIGTERM) }
            if await proc.exit.wait(timeout: .seconds(1)) { return .exited }
        } else {
            if proc.process.isRunning { proc.process.terminate() }
            if await proc.exit.wait(timeout: timeout) { return .exited }
        }
        if proc.exit.exitStatus == nil { kill(proc.pid, SIGKILL) }
        _ = await proc.exit.wait(timeout: .seconds(1))
        return .killed
    }

    private func displayReported(_ key: ScrcpySessionKey, _ proc: ScrcpyProcess, _ info: VirtualDisplayInfo) {
        guard let s = sessions[key], s.process === proc, !s.stopping else { return }
        displayHandlers.removeValue(forKey: key)?(info)
        offerMouse(key, display: info.displayId)
        if let page = s.page { Self.tell(TrackpadPage.text(width: info.width, height: info.height, dpi: info.dpi), page) }
        onChange?()
    }

    /// The phone's own screen: asked beside the start, so that it never takes time from one.
    private func measurePhone(_ key: ScrcpySessionKey, serial: String?) {
        guard let page = sessions[key]?.page, let adbPath, let serial, ScrcpyCommandBuilder.isValidSerial(serial) else { return }
        let exit = sessions[key]?.process.exit
        Task {
            let said = await ProcessRunner.run(adbPath, ["-s", serial] + TrackpadPage.ask, options: .init(timeout: 10, outputLimit: 4096))
            guard let said, exit?.exitStatus == nil else { return }
            Self.tell(TrackpadPage.text(answer: said.outputString), page)
        }
    }

    private static func tell(_ text: String?, _ page: URL) {
        if let text { try? Data(text.utf8).write(to: page, options: .atomic) }
    }

    private func offerMouse(_ key: ScrcpySessionKey, display: Int) {
        guard let s = sessions[key], let mouse = s.mouse else { return }
        onMouseWindow?(key, ScrcpyMouseWindow(display: display, serial: mouse.serial, gate: mouse.gate, exit: s.process.exit))
    }

    private func exited(_ key: ScrcpySessionKey, _ proc: ScrcpyProcess) {
        guard let s = sessions[key], s.process === proc else { return }
        displayHandlers[key] = nil
        if s.isRecording, key != .camera {
            let status = proc.exit.exitStatus ?? -1
            // Ended by Conduit: only a kill says something about the file.
            onRecordingClosed?(key, s.stopping && status != SIGKILL ? 0 : status, proc.stderrTail.summary)
        }
        if s.stopping {
            // stopAndWait clears the entry itself after its settle delay; plain stop() does it here.
            Task { @MainActor [weak self] in
                try? await Task.sleep(for: Self.settleDelay)
                guard let self, self.sessions[key]?.process === proc else { return }
                self.sessions[key] = nil
                self.onChange?()
            }
            return
        }
        let status = proc.exit.exitStatus ?? -1
        // The end can be faster than the line that explains it.
        if status != 0, !s.avoidsOpus, proc.stderrTail.lines.contains(where: { ScrcpyNotice.parse(line: $0) == .soundEncoderMissing }) {
            return soundEncoderMissing(key, s)
        }
        sessions[key] = nil
        let summary = proc.stderrTail.summary
        if status != 0 {
            if s.usesSoftwareEncoder, s.encoderFailures > 0,
               ProcessInfo.processInfo.systemUptime - s.startedAt < SoftwareEncoder.startWindow {
                Self.forgetSoftwareEncoder()
            }
            Self.log.notice("a session ended by itself: status \(status, privacy: .public), encoder failures \(s.encoderFailures, privacy: .public)")
            if Self.reportsGlobally(key) { lastError = summary ?? "scrcpy exited with status \(status)" }
        }
        onUnexpectedExit?(key, status, summary)
        onChange?()
    }

    private static func reportsGlobally(_ key: ScrcpySessionKey) -> Bool {
        switch key {
        case .app, .sound: return false
        case .screen, .desktop, .camera: return true
        }
    }

    // MARK: Process plumbing (off the main thread)

    nonisolated private static func environment(adbPath: String?, serverPath: String?) -> [String: String] {
        var env = ProcessInfo.processInfo.environment
        // SDL3 leaves unbundled processes at NSApplicationActivationPolicyProhibited when
        // SDL_MAC_BACKGROUND_APP=1, which hides scrcpy windows behind other apps and blocks focus.
        env.removeValue(forKey: "SDL_MAC_BACKGROUND_APP")
        // scrcpy asks for controller input in the background too: every open window would pass on the same
        // buttons, to a different display each. SDL prefers this, so only the front window does.
        env["SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS"] = "0"
        if let adbPath { env["ADB"] = adbPath }
        if let serverPath { env["SCRCPY_SERVER_PATH"] = serverPath }
        // The bundled client has no install prefix, so without this it looks for its window icons
        // under /usr/local/share and logs "Could not open icon image" on every launch.
        if let icons = Bundle.main.url(forResource: "scrcpy-icons", withExtension: nil),
           FileManager.default.fileExists(atPath: icons.appendingPathComponent("scrcpy.png").path) {
            env["SCRCPY_ICON_DIR"] = icons.path
        }
        let extra = ["/opt/homebrew/bin", "/usr/local/bin"]
        let path = env["PATH"] ?? "/usr/bin:/bin:/usr/sbin:/sbin"
        env["PATH"] = (extra.filter { !path.contains($0) } + [path]).joined(separator: ":")
        return env
    }

    nonisolated private static func spawn(
        path: String,
        arguments: [String],
        environment: [String: String],
        linesAtOnce: Bool,
        onDisplay: @escaping @Sendable (ScrcpyProcess, VirtualDisplayInfo) -> Void,
        onNotice: @escaping @Sendable (ScrcpyProcess, ScrcpyNotice) -> Void,
        onExit: @escaping @Sendable (ScrcpyProcess) -> Void
    ) async throws -> ScrcpyProcess {
        try await Task.detached(priority: .userInitiated) {
            let p = Process()
            p.executableURL = URL(fileURLWithPath: path)
            p.arguments = arguments
            p.environment = environment
            p.standardInput = FileHandle.nullDevice
            // The server's `New display ... (id=N)` line arrives on stdout; it is scanned and dropped.
            // The frame count has to come every second (`LineTerminal`).
            let terminal = linesAtOnce ? LineTerminal() : nil
            let outPipe = terminal == nil ? Pipe.closedToOthers() : nil
            p.standardOutput = terminal?.childEnd ?? outPipe
            let errPipe = Pipe.closedToOthers()
            p.standardError = errPipe
            let handle = ScrcpyProcess(process: p)
            let readOutput: @Sendable (Data) -> Void = { [watcher = handle.displayWatcher] chunk in
                handle.noticeWatcher.feed(chunk, stream: 1).forEach { onNotice(handle, $0) }
                if let info = watcher.feed(chunk, stream: 1) { onDisplay(handle, info) }
            }
            terminal?.read(readOutput)
            defer { terminal?.childStarted() }
            outPipe?.fileHandleForReading.readabilityHandler = { fh in
                let chunk = fh.availableData
                if chunk.isEmpty {
                    fh.readabilityHandler = nil
                } else {
                    readOutput(chunk)
                }
            }
            errPipe.fileHandleForReading.readabilityHandler = { [tail = handle.stderrTail, watcher = handle.displayWatcher] fh in
                let chunk = fh.availableData
                if chunk.isEmpty {
                    fh.readabilityHandler = nil
                } else {
                    tail.append(chunk)
                    handle.noticeWatcher.feed(chunk, stream: 2).forEach { onNotice(handle, $0) }
                    if let info = watcher.feed(chunk, stream: 2) { onDisplay(handle, info) }
                }
            }
            p.terminationHandler = { proc in
                handle.exit.complete(proc.terminationStatus)
                onExit(handle)
            }
            do {
                try p.run()
            } catch {
                p.terminationHandler = nil
                outPipe?.fileHandleForReading.readabilityHandler = nil
                errPipe.fileHandleForReading.readabilityHandler = nil
                throw LaunchError.spawnFailed(error.localizedDescription)
            }
            return handle
        }.value
    }
}
