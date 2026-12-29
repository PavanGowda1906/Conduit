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
    private(set) var sessions: [String: Session] = [:]
    private(set) var lastError: String?
    var onChange: (() -> Void)?

    private let scrcpy: ScrcpySessionManager
    /// Packages between the click and the launch. A second click must not start a second open:
    /// its `stopAndWait` would cancel the first one's launch in flight.
    private var opening: Set<String> = []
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

    func phase(_ package: String) -> Phase {
        if opening.contains(package) { return .opening }
        return scrcpy.isRunning(.app(package)) ? .open : .closed
    }

    /// `landscape`: a display as wide as the phone is tall, for games, video and tablet layouts.
    func open(package: String, label: String, landscape: Bool = false) {
        guard AndroidName.isValidPackage(package) else {
            report("\(label) can't be opened in a window (invalid app identifier)")
            return
        }
        guard let serial = AdbTarget.shared.streamingSerial else {
            report("Plug in the cable, or turn on Screen over Wi-Fi in Settings")
            return
        }
        let key = ScrcpySessionKey.app(package)
        guard !opening.contains(package), sessions[package] == nil, !scrcpy.isRunning(key) else { return }
        opening.insert(package)
        openClickedAt[package] = Date()
        onChange?()
        var config = ScrcpyConfig(
            mode: .appWindow(.conduitDefault(package: package)),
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
            self.sessions[package] = Session(label: label, serial: serial)
            self.onChange?()
            do {
                try await self.scrcpy.start(key, config: config) { [weak self] info in
                    self?.displayReady(package, info)
                }
            } catch {
                self.sessions[package] = nil
                self.report("\(label) could not open: \(error.localizedDescription)")
                return
            }
            if !self.scrcpy.isRunning(key), self.sessions[package]?.displayId == nil {
                self.sessions[package] = nil
                self.onChange?()
            }
        }
    }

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
        let label = sessions.removeValue(forKey: package)?.label ?? package
        if status != 0 {
            lastError = "\(label) closed: \(message.map(Self.withoutLogLevel) ?? "scrcpy exited with status \(status)")"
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
        }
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

    private func report(_ message: String) {
        lastError = message
        onChange?()
    }
}
