import AppKit
import ConduitHelpers
import ConduitScrcpy

/// Standalone App Windows (Apps tab › Open in Window): one scrcpy virtual display per app, titled
/// `Conduit · <App Name>`, with the G5 input defaults (`ScrcpyAppWindowOptions.conduitDefault`).
///
/// With `force_desktop_mode_on_external_displays=1` (this phone's own setting), a new virtual
/// display defaults to freeform, so the app opened as a small freeform box inside its Mac window
/// (P2c). As soon as scrcpy reports the display id, the display is set to fullscreen
/// (`cmd window set-display-windowing-mode -d <id> 1`, G2c), which also switches a task that
/// already opened freeform (P2e). Nothing global changes: App Windows never touch
/// `FreeformSettingsGuard`, and the display and its mode go away with the scrcpy process.
@MainActor
final class AppWindowController {
    struct Session: Equatable {
        let label: String
        let serial: String
        /// Known once scrcpy reports its virtual display.
        var displayId: Int?
        var fullscreen: Fullscreen = .pending
        /// It ran on the phone and moves here (`ContinueHere`).
        var continued: ContinueHere.App?
        var hasArrived = false
    }

    enum Fullscreen: Equatable {
        case pending
        case applied
        case failed(String)
    }

    enum Phase: Equatable {
        case closed
        /// Clicked, until the scrcpy process is spawned: the card shows a disabled "Opening…".
        case opening
        case open
    }

    /// Open (or opening) App Windows by package.
    private(set) var sessions: [String: Session] = [:] {
        didSet {
            for (package, twin) in twins where sessions[package] == nil {
                twins[package] = nil
                twin.stop()
            }
        }
    }
    /// What lets an app move into its window and back without starting over.
    private var twins: [String: ScreenTwin] = [:]
    private(set) var lastError: String?
    var onChange: (() -> Void)?
    /// How moving a running app here went, with the app's name.
    var onContinued: ((String, ContinueHere.Arrival) -> Void)?
    /// The app would start over in its window: nothing was moved, and the window is closed again. `always`: so it is on
    /// this phone.
    var onWouldStartOver: ((_ serial: String, _ always: Bool) -> Void)?

    /// It did not open, or closed because of an error.
    var onProblem: ((_ package: String, _ message: String) -> Void)?

    private let scrcpy: ScrcpySessionManager
    /// Packages between the click and the launch. A second click must not start a second open:
    /// its `stopAndWait` would cancel the first one's launch in flight.
    private var opening: Set<String> = []
    /// Those of them that run on the phone already and move here.
    private var continuing: Set<String> = []
    /// When Open in Window was clicked. A Stop within the double-click interval is the second
    /// click of a double-click on Open (the button turns into Stop under the pointer), not a stop.
    private var openClickedAt: [String: Date] = [:]

    init(scrcpy: ScrcpySessionManager) {
        self.scrcpy = scrcpy
    }

    /// Opening or open (the Apps tab's Running count and filter).
    func isOpen(_ package: String) -> Bool {
        phase(package) != .closed
    }

    /// An app that ran on the phone is on its way into its window.
    var isBringing: Bool { !continuing.isEmpty || sessions.values.contains { $0.continued != nil && !$0.hasArrived } }

    /// Closing its window hands the app back to the phone.
    func goesBackToPhone(_ package: String) -> Bool {
        sessions[package]?.continued != nil
    }

    func phase(_ package: String) -> Phase {
        if opening.contains(package) { return .opening }
        return scrcpy.isRunning(.app(package)) ? .open : .closed
    }

    /// `landscape`: a display as wide as the phone is tall, for games, video and tablet layouts.
    /// `continuing`: it runs on the phone already and moves into the window, once that is there.
    func open(package: String, label: String, landscape: Bool = false, continuing app: ContinueHere.App? = nil) {
        guard AndroidName.isValidPackage(package) else {
            report("\(label) can't be opened in a window (invalid app identifier)", package)
            return
        }
        guard let serial = AdbTarget.shared.streamingSerial else {
            report("Plug in the cable, or turn on Screen over Wi-Fi in Settings", package)
            return
        }
        let key = ScrcpySessionKey.app(package)
        guard !opening.contains(package), sessions[package] == nil, !scrcpy.isRunning(key) else { return }
        opening.insert(package)
        if app == nil { openClickedAt[package] = Date() } else { continuing.insert(package) }
        onChange?()
        var config = ScrcpyConfig(
            mode: .appWindow(app == nil ? .conduitDefault(package: package) : .continued(package: package)),
            serial: serial,
            windowTitle: ConduitWindowTitle.appWindow(name: label, fallback: package)
        )
        if lastError != nil {
            lastError = nil
            onChange?()
        }
        Task { [weak self] in
            guard let self else { return }
            defer {
                self.opening.remove(package)
                self.continuing.remove(package)
                self.onChange?()
            }
            if landscape {
                let size = await PhoneAppInspector.displaySize(serial: serial).landscape
                config.mode = .appWindow(.landscape(package: package, width: size.width, height: size.height))
            }
            // A window closed a moment ago may still be shutting down; scrcpy ignores a start for
            // a key it still holds.
            await self.scrcpy.stopAndWait(sessionKey: key)
            guard self.sessions[package] == nil, !self.scrcpy.isRunning(key) else { return }
            self.sessions[package] = Session(label: label, serial: serial, continued: app)
            self.onChange?()
            do {
                try await self.scrcpy.start(key, config: config) { [weak self] info in
                    self?.displayReady(package, info)
                }
            } catch {
                self.sessions[package] = nil
                if app != nil { self.onContinued?(label, .stayed) }
                self.report("\(label) could not open: \(error.localizedDescription)", package)
                return
            }
            if !self.scrcpy.isRunning(key), self.sessions[package]?.displayId == nil {
                self.sessions[package] = nil
                self.onChange?()
            }
        }
    }

    func bringToFront(_ package: String) { scrcpy.bringToFront(.app(package)) }

    func stop(package: String) {
        if let clicked = openClickedAt[package], Date().timeIntervalSince(clicked) < NSEvent.doubleClickInterval { return }
        openClickedAt[package] = nil
        scrcpy.stop(.app(package))
        if sessions.removeValue(forKey: package) != nil { onChange?() }
    }

    func clearError() {
        guard lastError != nil else { return }
        lastError = nil
        onChange?()
    }

    /// The App Window's scrcpy exited on its own: window closed (status 0), phone unplugged, or
    /// a failure.
    func sessionEnded(package: String, status: Int32, message: String?) {
        openClickedAt[package] = nil
        let session = sessions.removeValue(forKey: package)
        let label = session?.label ?? package
        if let session, session.continued != nil, !session.hasArrived { onContinued?(label, .stayed) }
        if status != 0 {
            return report("\(label) closed: \(message.map(Self.withoutLogLevel) ?? "scrcpy exited with status \(status)")", package)
        }
        onChange?()
    }

    /// `WARN: Device disconnected` -> `Device disconnected`.
    private static func withoutLogLevel(_ line: String) -> String {
        for level in ["ERROR: ", "WARN: ", "INFO: ", "[server] ERROR: ", "[server] WARN: "] where line.hasPrefix(level) {
            return String(line.dropFirst(level.count))
        }
        return line
    }

    /// After every session change: forget windows whose scrcpy is gone, so no stale display id
    /// outlives its window.
    func sessionsChanged() {
        let alive = sessions.filter { scrcpy.isRunning(.app($0.key)) }
        guard alive.count != sessions.count else { return }
        sessions = alive
        onChange?()
    }

    // MARK: Fullscreen display

    private func displayReady(_ package: String, _ info: VirtualDisplayInfo) {
        guard var session = sessions[package] else { return }
        session.displayId = info.displayId
        sessions[package] = session
        onChange?()
        let serial = session.serial
        let goesOn = session.continued == nil ? nil : Task { await makeAlike(package, display: info.displayId, serial: serial) }
        Task {
            let result = await Self.makeFullscreen(serial: serial, display: info.displayId)
            // Closed (or reopened on another display) meanwhile.
            guard var current = sessions[package], current.displayId == info.displayId else { return }
            current.fullscreen = result
            sessions[package] = current
            if case .failed(let reason) = result {
                lastError = "\(current.label) may show as a small window inside its Mac window: \(reason)"
            }
            onChange?()
            guard let app = current.continued, let goesOn else { return }
            let answer = await goesOn.value
            guard sessions[package]?.displayId == info.displayId else { return }
            if answer == .ready { return await bring(app, to: info.displayId, serial: serial) }
            sessions[package] = nil
            scrcpy.stop(.app(package))
            onWouldStartOver?(serial, answer == .refused)
            onChange?()
        }
    }

    // MARK: Continue here

    /// Whether the app can go on in its window where it was.
    private func makeAlike(_ package: String, display: Int, serial: String) async -> ScreenTwin.Answer {
        guard let adb = TunnelModel.locateADB(), let twin = ScreenTwin(adb: adb, serial: serial, display: display) else { return .failed }
        twins[package] = twin
        return await twin.start()
    }

    /// It was opened on the phone again while its window is here: an app with one page only leaves the window empty then.
    /// Not into a window from the Apps page: the app would end with it.
    func fetchAgain(_ app: ContinueHere.App) -> Bool {
        guard var session = sessions[app.package], session.continued != nil, let display = session.displayId else { return false }
        session.continued = app
        session.hasArrived = false
        sessions[app.package] = session
        onChange?()
        Task { await bring(app, to: display, serial: session.serial, again: true) }
        return true
    }

    /// Moves the running app into its window, which is there and shows apps full screen by now. `again`: that window has
    /// had it before and may still show another page of it.
    private func bring(_ app: ContinueHere.App, to display: Int, serial: String, again: Bool = false) async {
        let arrival = await Self.move(app, to: display, serial: serial)
        // Closed meanwhile: then the app went back with it.
        guard var session = sessions[app.package], session.displayId == display else { return }
        if arrival == .stayed, !again {
            sessions[app.package] = nil
            scrcpy.stop(.app(app.package))
        } else {
            session.hasArrived = true
            sessions[app.package] = session
        }
        onContinued?(session.label, arrival)
        onChange?()
        guard arrival == .ended else { return }
        do {
            let found = try await PhoneShell.run(serial: serial, PhoneShellCommand.resolveLauncher(package: app.package))
            guard let component = LauncherComponent.parse(resolveActivityOutput: found, package: app.package) else { return }
            _ = try await PhoneShell.run(serial: serial, PhoneShellCommand.focusLauncher(component: component, display: display))
        } catch {
            report("\(session.label) could not start again: \(error.localizedDescription)", app.package)
        }
    }

    /// Android does not say whether it moved anything, so the phone is asked where the app is.
    nonisolated private static func move(_ app: ContinueHere.App, to display: Int, serial: String) async -> ContinueHere.Arrival {
        _ = try? await PhoneShell.run(serial: serial, PhoneShellCommand.move(rootTaskId: app.rootTaskId, toDisplay: display))
        var last: ContinueHere.Arrival?
        for pause in [200, 500, 1000] {
            try? await Task.sleep(for: .milliseconds(pause))
            guard let apps = try? await PhoneShell.run(serial: serial, PhoneShellCommand.openApps, checkRefusal: false, rejectTruncated: true) else { continue }
            last = ContinueHere.arrival(ofTask: app.taskId, on: display, in: apps) ?? last
            if last == .here { return .here }
        }
        return last ?? .stayed
    }

    /// `set-display-windowing-mode 1`, then reads the mode back.
    nonisolated private static func makeFullscreen(serial: String, display: Int) async -> Fullscreen {
        do {
            _ = try await PhoneShell.run(serial: serial, PhoneShellCommand.setDisplayWindowingMode(display: display, .fullscreen))
            let reply = try await PhoneShell.run(serial: serial, PhoneShellCommand.getDisplayWindowingMode(display: display))
            guard let parsed = DisplayWindowingMode.parse(reply: reply), parsed.displayId == display else {
                return .failed("the phone did not report the display's window mode")
            }
            return parsed.mode == .fullscreen ? .applied : .failed("the phone kept the display \(parsed.mode.rawValue)")
        } catch let error as PhoneShellError where error.isUnknownCommand {
            // Stock Android up to 15 can't be told: apps open full screen there by themselves.
            return .applied
        } catch {
            return .failed(error.localizedDescription)
        }
    }

    private func report(_ message: String, _ package: String) {
        lastError = message
        onProblem?(package, message)
        onChange?()
    }
}
