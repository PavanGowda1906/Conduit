import Foundation

// vivo's double-tap on the home screen puts the phone to sleep, which locks it and freezes the
// mirror. While the Mirror runs Conduit holds that setting off and switches only the panel instead.
// `DoubleTapTakeover` keeps the setting; `PhoneShellCommand` has the scripts that run on the phone.

/// Something the user did to the phone's glass or to its picture in the mirror.
public enum GlassEvent: Equatable, Sendable {
    /// Two quick taps on the home screen, checked by the phone.
    case doubleTap
    /// The dark glass was double-tapped: the touch screen itself reports that as a wake key.
    case wake
    case mirrorDoubleClick
    /// The home screen locked the phone, and Conduit opened it again: its panel is lit now.
    case homeLockUndone

    public enum Response: Equatable, Sendable {
        case darken
        case light
        /// Only if the phone says its home screen is in front (`PhoneShellCommand.homeInFront`).
        case ifHome(turnOff: Bool)
    }

    /// A line from `PhoneShellCommand.holdDoubleTap`; nil for every other line.
    public static func parse(line: String) -> GlassEvent? {
        switch line {
        case "TAP2": return .doubleTap
        case "WAKE": return .wake
        default: return nil
        }
    }

    public func response(panelOff: Bool) -> Response? {
        switch self {
        // Dark glass reports no touches, so it is lit even if Conduit believes otherwise: the power
        // button lights it without a word from scrcpy.
        case .doubleTap: return .darken
        case .wake: return panelOff ? .light : nil
        case .mirrorDoubleClick: return .ifHome(turnOff: !panelOff)
        case .homeLockUndone: return panelOff ? .light : .darken
        }
    }

    /// The answer of `PhoneShellCommand.homeInFront`.
    public static func isHome(answer: String) -> Bool {
        answer.trimmingCharacters(in: .whitespacesAndNewlines) == "HOME"
    }
}

/// The answer of `PhoneShellCommand.readDoubleTap`.
public struct DoubleTapReading: Equatable, Sendable {
    public let serialNo: String
    /// A double-tap on the home screen locks the phone. False too on phones without the setting.
    public let locks: Bool

    public init(serialNo: String, locks: Bool) {
        self.serialNo = serialNo
        self.locks = locks
    }

    public init?(output: String) {
        let lines = output.split(whereSeparator: \.isNewline).map { $0.trimmingCharacters(in: .whitespaces) }
        guard lines.count == 2, FreeformSettingsPlan.isValidSerialNo(lines[0]) else { return nil }
        self.init(serialNo: lines[0], locks: lines[1] == "1")
    }
}

/// A running `PhoneShellCommand.holdDoubleTap`.
@MainActor
public protocol DoubleTapWatcher: AnyObject {
    /// Ends it; the phone then puts the setting back by itself.
    func close()
}

extension LineProcess: DoubleTapWatcher {}

/// Holds vivo's double-tap setting off while the mirror runs, and makes sure it comes back.
///
/// The phone-side watcher owns the setting: it switches it off, and back on when its connection
/// ends for any reason (mirror closed, Conduit quit or crashed, link lost). The Mac's record covers
/// what the watcher cannot: it was killed, or the phone restarted. It is written before the phone
/// is touched and cleared only after reading the setting back, so a leftover 0 is never mistaken
/// for the user's own choice. A setting the user keeps off is never touched.
@MainActor
public final class DoubleTapTakeover {
    public typealias Run = @MainActor (_ serial: String, _ command: [String]) async throws -> String
    public typealias Open = @MainActor (_ serial: String, _ command: [String], _ onLine: @escaping @MainActor (String) -> Void,
                                        _ onExit: @escaping @MainActor () -> Void) async -> DoubleTapWatcher?

    /// Between tries to start a watcher that failed or ended while the mirror runs.
    static let restartDelays: [Duration] = [.seconds(1), .seconds(2), .seconds(5), .seconds(15), .seconds(30)]
    static let recoveryDelay: Duration = .seconds(30)
    /// A watcher that held the setting this long was fine: the delays start over.
    static let healthyHold: Duration = .seconds(30)
    /// How long a closed watcher may take to put the setting back and end.
    static let closeDeadline: Duration = .seconds(4)

    private let run: Run
    private let open: Open
    private let current: @MainActor () -> String?
    private let load: @MainActor () -> [String]
    private let save: @MainActor ([String]) -> Void
    private let pause: @MainActor (Duration) async -> Void
    private let now: @MainActor () -> ContinuousClock.Instant
    private let queue = SerialTaskQueue()

    /// The adb serial of the phone to hold; nil gives the setting back.
    private var wanted: String?
    private var watcher: DoubleTapWatcher?
    private var watcherSerial: String?
    private var watcherExit = ExitGate()
    /// When the running watcher said `HELD`.
    private var heldSince: ContinuousClock.Instant?
    private var lastSerial: String?
    private var failures = 0
    /// This phone's setting is off by the user's choice, or it refused: not tried again this time.
    private var declined = false
    private var recovering = false
    /// Changes with every `hold`, so a delayed restart from before it does nothing.
    private var generation = 0

    /// The setting is off right now, for the mirror that asked.
    public var isHeld: Bool { heldSince != nil && watcher != nil && wanted != nil && watcherSerial == wanted }
    public var onEvent: ((GlassEvent) -> Void)?

    /// - `run`: one phone command; throws unless the phone accepted it.
    /// - `current`: the adb serial the phone answers on now.
    /// - `load` / `save`: serial numbers of phones whose setting Conduit has yet to give back.
    public init(run: @escaping Run, open: @escaping Open, current: @escaping @MainActor () -> String?,
                load: @escaping @MainActor () -> [String], save: @escaping @MainActor ([String]) -> Void,
                pause: @escaping @MainActor (Duration) async -> Void = { try? await Task.sleep(for: $0) },
                now: @escaping @MainActor () -> ContinuousClock.Instant = { .now }) {
        self.run = run
        self.open = open
        self.current = current
        self.load = load
        self.save = save
        self.pause = pause
        self.now = now
    }

    /// Holds the setting on the phone at `serial`, or gives it back (nil).
    public func hold(on serial: String?) {
        guard serial != wanted else { return }
        wanted = serial
        generation += 1
        failures = 0
        declined = false
        queue.enqueue { [weak self] in await self?.settle() }
    }

    /// Gives back what an earlier session left behind. Called whenever the phone may be reachable.
    public func recover() {
        guard wanted == nil, !recovering, current() != nil, !load().isEmpty else { return }
        recovering = true
        queue.enqueue { [weak self] in
            guard let self else { return }
            let settled = self.wanted != nil ? true : await self.giveBack()
            if settled { self.recovering = false } else { self.recoverLater() }
        }
    }

    public func waitUntilIdle() async { await queue.waitUntilIdle() }

    /// For app termination: ends the watcher without waiting. The caller then confirms with
    /// `PhoneShellCommand.giveBackDoubleTap`.
    public func closeNow() {
        wanted = nil
        generation += 1
        watcher?.close()
    }

    private func settle() async {
        if let watcher, watcherSerial != wanted {
            watcher.close()
            watcherSerial = nil
            // The old one gives the setting back before a new one may take it again.
            _ = await watcherExit.wait(for: Self.closeDeadline)
            if self.watcher === watcher { self.watcher = nil }
        }
        guard let serial = wanted else {
            if !(await giveBack()), !recovering {
                recovering = true
                recoverLater()
            }
            return
        }
        guard watcher == nil, !declined else { return }
        await take(serial)
    }

    private func take(_ serial: String) async {
        lastSerial = serial
        guard let output = try? await run(serial, PhoneShellCommand.readDoubleTap),
              let reading = DoubleTapReading(output: output),
              let command = try? PhoneShellCommand.holdDoubleTap(serialNo: reading.serialNo) else { return restartLater() }
        guard wanted == serial else { return }
        let record = load()
        guard reading.locks || record.contains(reading.serialNo) else {
            declined = true
            return
        }
        if !record.contains(reading.serialNo) { save(record + [reading.serialNo]) }
        let exit = ExitGate()
        watcherExit = exit
        heldSince = nil
        let opened = await open(serial, command, { [weak self] line in
            guard let self, self.watcherExit === exit else { return }
            self.heard(line)
        }, { [weak self] in
            exit.finish()
            guard let self, self.watcherExit === exit else { return }
            self.watcher = nil
            self.watcherEnded(serial)
        })
        guard let opened else { return restartLater() }
        watcherSerial = serial
        watcher = exit.isFinished ? nil : opened
    }

    private func heard(_ line: String) {
        if line == "HELD" {
            heldSince = now()
        } else if line.hasPrefix("Error") {
            declined = true
        } else if isHeld, let event = GlassEvent.parse(line: line) {
            onEvent?(event)
        }
    }

    /// It ended although the mirror still runs.
    private func watcherEnded(_ serial: String) {
        guard wanted == serial else { return }
        if declined {
            queue.enqueue { [weak self] in _ = await self?.giveBack() }
        } else {
            if let heldSince, now() - heldSince > Self.healthyHold { failures = 0 }
            restartLater()
        }
    }

    private func restartLater() {
        let delay = Self.restartDelays[min(failures, Self.restartDelays.count - 1)]
        failures += 1
        let started = generation
        Task { [weak self, pause] in
            await pause(delay)
            guard let self, self.generation == started else { return }
            self.queue.enqueue { [weak self] in await self?.settle() }
        }
    }

    private func recoverLater() {
        Task { [weak self, pause] in
            await pause(Self.recoveryDelay)
            guard let self else { return }
            self.recovering = false
            self.recover()
        }
    }

    /// True when nothing is left to do for the phone that answered. False: nobody answered.
    private func giveBack() async -> Bool {
        guard !load().isEmpty else { return true }
        var tried: [String] = []
        for serial in [lastSerial, current()].compactMap({ $0 }) where !tried.contains(serial) {
            tried.append(serial)
            guard let output = try? await run(serial, PhoneShellCommand.readDoubleTap),
                  let reading = DoubleTapReading(output: output) else { continue }
            guard load().contains(reading.serialNo) else { return true }
            if !reading.locks {
                guard let command = try? PhoneShellCommand.giveBackDoubleTap(serialNo: reading.serialNo),
                      (try? await run(serial, command)) != nil else { continue }
            }
            save(load().filter { $0 != reading.serialNo })
            return true
        }
        return false
    }
}

/// Finishes once; waiting ends then or at the deadline.
@MainActor
private final class ExitGate {
    private(set) var isFinished = false
    private var waiters: [CheckedContinuation<Void, Never>] = []

    func finish() {
        isFinished = true
        let all = waiters
        waiters = []
        all.forEach { $0.resume() }
    }

    func wait(for limit: Duration) async -> Bool {
        if isFinished { return true }
        let timer = Task { [weak self] in
            try? await Task.sleep(for: limit)
            guard !Task.isCancelled, let self else { return }
            let all = self.waiters
            self.waiters = []
            all.forEach { $0.resume() }
        }
        await withCheckedContinuation { waiters.append($0) }
        timer.cancel()
        return isFinished
    }
}

/// The lines of the bundled scrcpy client that Conduit acts on.
public enum ScrcpyNotice: Equatable, Sendable {
    /// Its server switched the phone's panel.
    case panel(on: Bool)
    /// The mirrored picture was double-clicked (`scripts/scrcpy-double-click.patch`).
    case doubleClick
    /// The phone's video encoder gave up (`SoftwareEncoder`).
    case encoderFailed
    /// The phone does not have the encoder it was asked for, as after a system update.
    case encoderMissing
    /// The phone has no encoder for the sound, which ends the session.
    case soundEncoderMissing
    /// The phone does not let adb create mouse, keyboard or controller devices, which ends the session.
    case devicesRefused
    /// Pictures shown in the last second (`--print-fps`).
    case frames(Int)
    /// How much later than the best ones pictures came in the last second, in milliseconds
    /// (`scripts/scrcpy-picture-delay.patch`).
    case picturesLate(Int)
    /// A running window has its mouse for Game Mode, or its ordinary one again
    /// (`scripts/scrcpy-game-mode.patch`). Also the answer when it could not.
    case gameMode(on: Bool)
    /// The mouse helper on the phone takes no more events (`scripts/scrcpy-true-mouse.patch`).
    case trueMouseStuck
    /// The phone lets adb show its screen but not click or type on it: a switch of its maker is off.
    case inputRefused
    /// A click on the picture woke the phone (`scripts/scrcpy-home-click.patch`).
    case wokePhone
    /// ⌘V or Ctrl+V with a file or a picture; the client did nothing with it (`HandOver`).
    case pasted
    /// Something is dragged over the window, or no longer. A drop ends it too.
    case dragged(over: Bool)
    case dropped(DroppedFile)

    /// Said once for a window. The switches are Xiaomi's and ColorOS'; other makers have none. Xiaomi's counts after a restart.
    public static let inputRefusedTitle = "The phone doesn't take clicks from here"
    public static let inputRefusedDetail =
        "Switch on USB debugging (Security settings) or Disable permission monitoring in its Developer options, then restart the phone."

    /// Also found in the client binary, to tell a client that reports double-clicks.
    public static let doubleClickMarker = "Conduit: double click"
    /// The same for a client that reports `picturesLate`: what asks it to, in its environment.
    public static let pictureDelayVariable = "CONDUIT_PICTURE_DELAY"
    /// The same for a client that answers `gameMode`.
    public static let gameModeMarker = "Conduit: game mode "

    public static func parse(line: String) -> ScrcpyNotice? {
        if line == "INFO: " + doubleClickMarker { return .doubleClick }
        if line == "INFO: Conduit: woke the phone" { return .wokePhone }
        if line == "INFO: Conduit: paste" { return .pasted }
        if line == "INFO: Conduit: drag over" { return .dragged(over: true) }
        if line == "INFO: Conduit: drag end" { return .dragged(over: false) }
        if let drop = DroppedFile.parse(line: line) { return .dropped(drop) }
        if line.hasPrefix("[server] ERROR: Capture/encoding error") { return .encoderFailed }
        if ["encoder '", "encoder type for "].contains(where: { line.hasPrefix("[server] ERROR: Video " + $0) })
            || line.hasPrefix("[server] ERROR: Could not create video encoder") { return .encoderMissing }
        if line.contains("Failed to initialize audio/") { return .soundEncoderMissing }
        if line.hasPrefix("java.io.IOException: android.system.ErrnoException: open failed: ") { return .devicesRefused }
        if let frames = FrameLine.parse(line) { return .frames(frames) }
        if line == "INFO: \(gameModeMarker)on" { return .gameMode(on: true) }
        if line == "INFO: \(gameModeMarker)off" { return .gameMode(on: false) }
        if line == "INFO: Conduit: true mouse stuck" { return .trueMouseStuck }
        if line.hasPrefix("[server] ERROR: "), line.contains("INJECT_EVENTS permission") { return .inputRefused }
        if line.hasPrefix("INFO: Conduit: pictures "), line.hasSuffix(" ms late") {
            return Int(line.dropFirst(24).dropLast(8)).flatMap { $0 >= 0 ? .picturesLate($0) : nil }
        }
        return PanelPowerLog.parse(line: line).map { .panel(on: $0) }
    }
}
