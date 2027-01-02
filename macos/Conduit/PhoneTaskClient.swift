import ConduitHelpers
import ConduitScrcpy
import Foundation

enum PhoneShellError: Error, LocalizedError, Equatable {
    case adbNotFound
    case invalidSerial
    case timedOut
    case failed(String)

    var errorDescription: String? {
        switch self {
        case .adbNotFound: return "adb not found"
        case .invalidSerial: return "Invalid phone serial"
        case .timedOut: return "The phone did not answer in time"
        case .failed where isUnknownCommand:
            return "This phone's Android has no way to do this from a computer. Do it on the phone."
        case .failed(let line): return line.isEmpty ? "The phone refused the command" : line
        }
    }

    /// The phone's shell does not know the command at all (an older Android release).
    var isUnknownCommand: Bool {
        if case .failed(let line) = self { return PhoneShellOutput.isUnknown(line) }
        return false
    }

    var isUnresolved: Bool {
        if case .failed(let line) = self { return PhoneShellOutput.isUnresolved(line) }
        return false
    }

    var isMissingActivity: Bool {
        if case .failed(let line) = self { return PhoneShellOutput.isMissingActivity(line) }
        return false
    }
}

/// Runs one `adb -s <serial> shell <tokens>` off the main actor. Tokens come from
/// `PhoneShellCommand`, which validates every value it places in a command.
enum PhoneShell {
    /// `checkRefusal` treats `Error...`, `Unknown command` and exception lines as failures; turn it off
    /// for listings, where such words can be part of an app name.
    static func run(serial: String, _ tokens: [String], timeout: TimeInterval = 4,
                    outputLimit: Int = AdbRunner.defaultOutputLimit, checkRefusal: Bool = true,
                    rejectTruncated: Bool = false) async throws -> String {
        try await exec(serial: serial, ["shell"] + tokens, timeout: timeout, outputLimit: outputLimit,
                       checkRefusal: checkRefusal, rejectTruncated: rejectTruncated)
    }

    /// Full adb arguments after `-s <serial>` (e.g. `exec-out ...`).
    /// `rejectTruncated` throws when the output hit `outputLimit` (a cut listing is not the phone's answer).
    static func exec(serial: String, _ arguments: [String], timeout: TimeInterval,
                     outputLimit: Int = AdbRunner.defaultOutputLimit, checkRefusal: Bool = true,
                     rejectTruncated: Bool = false) async throws -> String {
        guard ScrcpyCommandBuilder.isValidSerial(serial) else { throw PhoneShellError.invalidSerial }
        guard let r = await AdbRunner.run(["-s", serial] + arguments, timeout: timeout, outputLimit: outputLimit) else {
            throw PhoneShellError.adbNotFound
        }
        if r.timedOut { throw PhoneShellError.timedOut }
        if rejectTruncated && r.truncated { throw PhoneShellError.failed("The phone's answer was too long and was cut") }
        let output = r.output
        let refused = checkRefusal ? PhoneShellOutput.refusal(in: output) : nil
        guard r.status == 0, refused == nil else {
            throw PhoneShellError.failed(String((refused ?? "adb exited with status \(r.status)").prefix(160)))
        }
        return output
    }
}

/// Reads and drives the tasks on a PC Mode / App Window virtual display. Shell calls run off the
/// main actor.
actor PhoneTaskClient {
    private var launchers = LauncherCache()
    /// Before Android 13 no app may open another one on scrcpy's display, so the trampoline can't: the
    /// phone drops its start without a word (seen on Android 11).
    private var launchesByShell = false

    /// Stack list plus windowing modes in one round trip.
    func snapshot(serial: String) async throws -> [PhoneTask] {
        let out = try await PhoneShell.run(serial: serial, PhoneShellCommand.taskSnapshot, timeout: 4,
                                             outputLimit: 128 * 1024, checkRefusal: false, rejectTruncated: true)
        // R-30: a half-empty answer is a failed poll (it feeds the failure counter), never "no windows".
        do {
            return try PhoneTaskSnapshot.parseChecked(out)
        } catch PhoneTaskSnapshot.ParseError.markerMissing {
            throw PhoneShellError.failed("Task snapshot: the window-mode half is missing")
        } catch {
            throw PhoneShellError.failed("Task snapshot: no RootTask lines")
        }
    }

    func launch(serial: String, package: String, display: Int, mode: DisplayWindowingMode = .freeform) async throws {
        try await withLaunchers(of: serial) {
            let component = try await launcherComponent(serial: serial, package: package)
            _ = try await PhoneShell.run(serial: serial, PhoneShellCommand.launch(component: component, display: display, windowingMode: mode))
        }
    }

    func focus(serial: String, component: String, display: Int) async throws {
        _ = try await PhoneShell.run(serial: serial, PhoneShellCommand.focus(component: component, display: display))
    }

    /// Opens `package` as a freeform window at `bounds` (or a cascade position): through Conduit's
    /// trampoline, or by the shell itself on a phone that refuses the trampoline.
    func launchWithBounds(serial: String, package: String, display: Int, bounds: PixelRect?) async throws {
        if launchesByShell {
            return try await launchByShell(serial: serial, package: package, display: display, bounds: bounds)
        }
        _ = try await PhoneShell.run(serial: serial, PhoneShellCommand.launchWithBounds(package: package, display: display, bounds: bounds))
    }

    private func launchByShell(serial: String, package: String, display: Int, bounds: PixelRect?) async throws {
        try await withLaunchers(of: serial) {
            let component = try await launcherComponent(serial: serial, package: package)
            _ = try await PhoneShell.run(serial: serial, PhoneShellCommand.launchWindow(component: component, display: display))
        }
        for wait in [0, 150, 400, 900] {
            try await Task.sleep(for: .milliseconds(wait))
            let all = try await snapshot(serial: serial)
            let windows = PcModeTasks.windows(in: all, display: display)
            guard let window = windows.first(where: { $0.package == package }) else { continue }
            // An app that stays full screen has no place to go to.
            let place = bounds ?? PcModeTasks.cascade(in: all, display: display, index: windows.count - 1)
            if let place, window.windowingMode != .fullscreen, place != window.bounds {
                try await resize(serial: serial, entries: [(window.taskId, place)])
            }
            return
        }
        throw PhoneShellError.failed("The phone did not open it on this display")
    }

    /// Brings `package`'s window to the front with its launcher intent. Returns `false` (and sends
    /// nothing) when the package has no launcher activity.
    func focusLauncher(serial: String, package: String, display: Int) async throws -> Bool {
        try await withLaunchers(of: serial) {
            guard let component = try await resolveLauncherComponent(serial: serial, package: package) else { return false }
            _ = try await PhoneShell.run(serial: serial, PhoneShellCommand.focusLauncher(component: component, display: display))
            return true
        }
    }

    /// Brings one window to the front: its app's launcher intent, or, for an app without a
    /// launcher activity, the same MAIN/LAUNCHER intent on the task's base component. Both match
    /// the intent the trampoline opened the task with, so Android reuses the task instead of
    /// stacking a second root activity on it (a plain `-n` start would). The window's bounds are
    /// sent again in the same call, because OriginOS shifts a window it brings forward.
    func focusWindow(serial: String, window: PhoneTask, display: Int) async throws {
        try await withLaunchers(of: serial) {
            let target = try await raiseTarget(serial: serial, window: window)
            _ = try await PhoneShell.run(serial: serial, PhoneShellCommand.raise(target, display: display))
        }
    }

    /// Minimize: the desktop comes to the front (hiding every window, as vivo's caption `–` does
    /// for one), then `raising` (top first) come back above it at their bounds. One shell call.
    func minimize(serial: String, display: Int, raising windows: [PhoneTask]) async throws {
        try await desktopToFront(serial: serial, display: display, raising: windows)
    }

    private func desktopToFront(serial: String, display: Int, raising windows: [PhoneTask]) async throws {
        try await withLaunchers(of: serial) {
            let targets = try await raiseTargets(serial: serial, windows: windows)
            _ = try await PhoneShell.run(serial: serial, PhoneShellCommand.desktopToFront(display: display, raising: targets),
                                         timeout: 8)
        }
    }

    /// Home ("show desktop"), and the repair when the desktop vanished or came back as a standard
    /// task: closes any Conduit desktop on `display` that is not the display's home (OriginOS draws
    /// a full-width maximized caption bar on those), then starts the desktop as the home task and
    /// raises `raising` (top first) above it again.
    func restoreDesktop(serial: String, display: Int, raising windows: [PhoneTask] = []) async throws {
        let strays = Set(try await snapshot(serial: serial)
            .filter { t in
                t.component == PcModeTasks.desktopComponent && t.displayId == display
                    && t.rootActivityType != nil && t.rootActivityType != .home
            }
            .map(\.rootTaskId))
        for root in strays {
            _ = try await PhoneShell.run(serial: serial, PhoneShellCommand.close(rootTaskId: root))
        }
        try await desktopToFront(serial: serial, display: display, raising: windows)
    }

    /// Windows to raise, bottom first (`windows` is top first), at most one call's worth.
    private func raiseTargets(serial: String, windows: [PhoneTask]) async throws -> [PhoneShellCommand.RaiseTarget] {
        var out: [PhoneShellCommand.RaiseTarget] = []
        for w in windows.prefix(PhoneShellCommand.maxRaise).reversed() {
            out.append(try await raiseTarget(serial: serial, window: w))
        }
        return out
    }

    private func raiseTarget(serial: String, window: PhoneTask) async throws -> PhoneShellCommand.RaiseTarget {
        let package = window.package
        // A page like `Settings$WifiSettingsActivity` is a task of its own: the launcher intent would open the
        // app's first page instead (seen on Android 14).
        if window.component.contains("$") {
            return .init(component: window.component, taskId: window.taskId, bounds: window.bounds)
        }
        if AndroidName.isValidPackage(package),
           let launcher = try await resolveLauncherComponent(serial: serial, package: package) {
            return .init(component: launcher, taskId: window.taskId, bounds: window.bounds)
        }
        guard AndroidName.isValidComponent(window.component) else {
            throw PhoneShellError.failed("\(package.isEmpty ? "This window" : package) can't be brought to the front")
        }
        return .init(component: window.component, taskId: window.taskId, bounds: window.bounds)
    }

    /// Fallback for a task that ignored `task resize`.
    func makeResizeable(serial: String, taskId: Int) async throws {
        _ = try await PhoneShell.run(serial: serial, PhoneShellCommand.makeResizeable(taskId: taskId))
    }

    func close(serial: String, rootTaskId: Int) async throws {
        _ = try await PhoneShell.run(serial: serial, PhoneShellCommand.close(rootTaskId: rootTaskId))
    }

    func back(serial: String, display: Int) async throws {
        try await sendKey(serial: serial, .back, display: display)
    }

    /// Back, Home, Recents or a volume key on `display` (`input -d <id> keyevent <code>`).
    func sendKey(serial: String, _ key: PhoneShellCommand.NavigationKey, display: Int) async throws {
        _ = try await PhoneShell.run(serial: serial, PhoneShellCommand.key(key, display: display), timeout: 3)
    }

    /// A PNG of `display` (nil: the phone's own screen) in memory: `screencap -p` over `exec-out`,
    /// through the display's SurfaceFlinger id for a virtual display (G8). nil unless adb exited
    /// cleanly with a complete PNG (signature and IHDR checked). Never logged or written to disk.
    nonisolated static func capturePNG(serial: String, display: Int?, maxBytes: Int) async -> Data? {
        guard ScrcpyCommandBuilder.isValidSerial(serial) else { return nil }
        let command: [String]
        if let display, display != 0 {
            guard let listing = try? await PhoneShell.run(serial: serial, PhoneShellCommand.surfaceFlingerDisplays, timeout: 4,
                                                          outputLimit: 64 * 1024, checkRefusal: false),
                  let surfaceFlingerId = SurfaceFlingerDisplays.parse(listing)[display] else { return nil }
            command = PhoneShellCommand.screencapExecOut(surfaceFlingerId: surfaceFlingerId)
        } else {
            command = PhoneShellCommand.screencapMainDisplayExecOut
        }
        guard let result = await AdbRunner.runData(["-s", serial] + command, timeout: 6, maxBytes: maxBytes),
              result.succeeded, PngProbe.dimensions(of: result.data) != nil else { return nil }
        return result.data
    }

    /// Display setup right after scrcpy reports it: locked-orientation apps letterbox instead of
    /// rotating the display, the display defaults to freeform (only then does vivo honour the
    /// desktop's launch bounds), and Conduit's desktop starts as the display's home.
    ///
    /// Returns `false` when the phone has no per-display windowing mode (stock Android up to 15 does not
    /// know `cmd window set-display-windowing-mode`): the desktop still starts and apps open
    /// full screen on the PC Mode display instead of as windows.
    /// `styled`: whether the phone app can draw other pictures; an older one draws only its first.
    func prepareDesktop(serial: String, display: Int,
                        wallpaper: PcModeWallpaper) async throws -> (freeform: Bool, styled: Bool) {
        do {
            _ = try await PhoneShell.run(serial: serial, PhoneShellCommand.ignoreOrientationRequests(display: display))
        } catch let error as PhoneShellError where error.isUnknownCommand {
            // Older than Android 12: such an app turns the display, and the desktop still works.
        }
        var freeform = true
        do {
            _ = try await PhoneShell.run(serial: serial, PhoneShellCommand.setDisplayWindowingMode(display: display, .freeform))
        } catch let error as PhoneShellError where error.isUnknownCommand {
            freeform = false
        }
        launchesByShell = !freeform
        // Before it starts, so it opens in its colours. Without them it is still a desktop.
        let answer = try? await PhoneShell.run(serial: serial, PhoneShellCommand.findDesktopStyle, checkRefusal: false)
        let styled = answer?.split(whereSeparator: \.isNewline)
            .contains { $0.trimmingCharacters(in: .whitespaces) == PhoneShellCommand.desktopComponent } ?? false
        if styled, wallpaper != .clock { try? await style(serial: serial, display: display, wallpaper) }
        _ = try await PhoneShell.run(serial: serial, PhoneShellCommand.startDesktop(display: display))
        return (freeform, styled)
    }

    func style(serial: String, display: Int, _ wallpaper: PcModeWallpaper) async throws {
        _ = try await PhoneShell.run(serial: serial, PhoneShellCommand.styleDesktop(display: display, wallpaper))
    }

    /// `nil`: the phone app has no icons on its desktop.
    func desktopIcons(serial: String, _ request: DesktopIconsRequest) async throws -> DesktopIconsAnswer? {
        DesktopIconsAnswer.parse(try await PhoneShell.run(serial: serial, PhoneShellCommand.desktopIcons(request)))
    }

    /// Closes Conduit desktop tasks on `display` (all displays when `nil`). Used before PC Mode
    /// closes, so the desktop never moves onto the phone, and afterwards to clean up strays.
    func removeDesktops(serial: String, display: Int?) async throws {
        let roots = Set(try await snapshot(serial: serial)
            .filter { $0.component == PcModeTasks.desktopComponent && (display == nil || $0.displayId == display) }
            .map(\.rootTaskId))
        for root in roots {
            _ = try await PhoneShell.run(serial: serial, PhoneShellCommand.close(rootTaskId: root))
        }
    }

    func showDesktop(serial: String, display: Int) async throws {
        try await restoreDesktop(serial: serial, display: display)
    }

    // MARK: Quick Settings phone controls

    func systemState(serial: String) async throws -> PhoneSystemState {
        let out = try await PhoneShell.run(serial: serial, PhoneSystemCommand.read, timeout: 4, checkRefusal: false)
        return PhoneSystemState.parse(out)
    }

    func setSystemToggle(serial: String, _ toggle: PhoneSystemToggle, on: Bool) async throws {
        // Bluetooth and airplane mode answer only once the radios have switched.
        _ = try await PhoneShell.run(serial: serial, PhoneSystemCommand.set(toggle, on: on), timeout: 10)
    }

    func setRinger(serial: String, _ mode: PhoneRingerMode) async throws {
        _ = try await PhoneShell.run(serial: serial, PhoneSystemCommand.setRinger(mode))
    }

    /// Sends `entries` as one shell call. While a call is in flight, newer requests replace older
    /// pending ones, so a burst of layout changes costs at most two round trips.
    /// R-37: sent as asked. Callers already serialise through PC Mode's action queue; the old
    /// actor-level coalescing could never run, and would have reported success for a dropped
    /// layout.
    func resize(serial: String, entries: [(taskId: Int, bounds: PixelRect)]) async throws {
        _ = try await PhoneShell.run(serial: serial, PhoneShellCommand.resize(entries))
    }

    private func launcherComponent(serial: String, package: String) async throws -> String {
        guard let component = try await resolveLauncherComponent(serial: serial, package: package) else {
            throw PhoneShellError.failed("\(package) has no launcher activity")
        }
        return component
    }

    /// An update can rename an app's launcher activity after it was looked up. Then the phone is asked
    /// again and `action` runs once more.
    private func withLaunchers<Value>(of serial: String, _ action: () async throws -> Value) async throws -> Value {
        do {
            return try await action()
        } catch let error as PhoneShellError where error.isMissingActivity {
            guard launchers.forget(serial) else { throw error }
            return try await action()
        }
    }

    /// `nil` when the phone resolves no launcher activity for `package`. Hits are cached.
    private func resolveLauncherComponent(serial: String, package: String) async throws -> String? {
        if let cached = launchers[serial, package] { return cached }
        let out = try await PhoneShell.run(serial: serial, PhoneShellCommand.resolveLauncher(package: package))
        guard let component = LauncherComponent.parse(resolveActivityOutput: out, package: package) else { return nil }
        launchers[serial, package] = component
        return component
    }
}
