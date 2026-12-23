import Foundation

/// Builds the `adb shell` commands PC Mode and App Windows send to the phone. No I/O.
///
/// `adb shell` joins its arguments into one string that the phone's `sh` parses, so every value
/// placed in a command is a validated integer, a validated package or component name, or a
/// constant. Free text never reaches these builders. Window-manager commands call `cmd activity` /
/// `cmd window` directly: the `am` wrapper script costs about 30 ms per call on the phone.
public enum PhoneShellCommand {
    public enum Failure: Error, Equatable, Sendable {
        case invalidArgument(String)
    }

    /// Global settings PC Mode may change, each journaled and restored.
    public enum GlobalSetting: String, Sendable, CaseIterable, Codable {
        case enableFreeformSupport = "enable_freeform_support"
        /// Forces system decorations (and vivo's launcher) onto every public display. vivo's
        /// launcher crash-loops on such a display larger than 1080p, which breaks gesture
        /// navigation on the phone, so PC Mode turns this off for its session.
        case forceDesktopModeOnExternalDisplays = "force_desktop_mode_on_external_displays"
    }

    /// Android `KeyEvent` codes sent with `input keyevent`.
    public enum NavigationKey: Int, Sendable {
        case home = 3
        case back = 4
        case volumeUp = 24
        case volumeDown = 25
        /// KEYCODE_APP_SWITCH: Recents.
        case appSwitch = 187
    }

    /// Most resizes batched into one shell call.
    public static let maxResizeBatch = 16
    public static let displayIdRange = 0...Int(Int32.max)
    public static let taskIdRange = 1...Int(Int32.max)
    /// The Conduit desktop shown behind PC Mode windows (G7). Relaunching it is "show desktop".
    public static let desktopComponent = "com.conduit.companion/.DesktopActivity"
    /// Conduit's launch-with-bounds trampoline. It is guarded by `android.permission.DUMP`, so only
    /// the adb shell can start it; it opens the app as a freeform window on its own display.
    public static let launchTrampolineComponent = "com.conduit.companion/.DesktopLaunchActivity"

    // MARK: Tasks

    /// Root and task lines of `stack list` (its per-root configuration lines would push the
    /// output past 16 KiB), then the marker, then the root and child `Task{` lines of `dumpsys`.
    public static let taskSnapshot: [String] = [
        "cmd activity stack list | grep -E '^RootTask |^ +taskId='; echo \(PhoneTaskSnapshot.marker);"
            + " dumpsys activity activities | grep -E '^Display #|^ {2,4}[*] Task[{]'",
    ]

    public static func launch(component: String, display: Int, windowingMode: DisplayWindowingMode) throws -> [String] {
        try ["cmd", "activity", "start-activity", "--display", displayArg(display),
             "--windowingMode", String(windowingMode.rawValue), "-n", componentArg(component)]
    }

    /// Relaunching a task's launcher activity brings that task to the front.
    public static func focus(component: String, display: Int) throws -> [String] {
        try ["cmd", "activity", "start-activity", "--display", displayArg(display), "-n", componentArg(component)]
    }

    /// Brings an app's existing window to the front. The intent has the same action, category and
    /// component as the trampoline's launch, so Android reuses that task instead of stacking a
    /// second root activity on it.
    public static func focusLauncher(component: String, display: Int) throws -> [String] {
        try ["cmd", "activity", "start-activity", "--display", displayArg(display), "-a", "android.intent.action.MAIN",
             "-c", "android.intent.category.LAUNCHER", "-n", componentArg(component)]
    }

    /// Opens `package` through Conduit's trampoline on `display`, as a freeform window at `bounds`
    /// (all four edges, non-negative) or at the phone's cascade position when `bounds` is `nil`.
    /// The extras are the ones DesktopLaunchRequest.kt reads on the phone.
    public static func launchWithBounds(package: String, display: Int, bounds: PixelRect?) throws -> [String] {
        guard AndroidName.isValidPackage(package) else { throw Failure.invalidArgument("package") }
        var tokens = try ["cmd", "activity", "start-activity", "--display", displayArg(display),
                          "-n", launchTrampolineComponent, "--es", "conduit.package", package]
        if let b = bounds {
            guard b.left >= 0, b.top >= 0 else { throw Failure.invalidArgument("bounds") }
            tokens += ["--ei", "conduit.left", String(b.left), "--ei", "conduit.top", String(b.top),
                       "--ei", "conduit.right", String(b.right), "--ei", "conduit.bottom", String(b.bottom)]
        }
        return tokens
    }

    public static func showDesktop(display: Int) throws -> [String] {
        try focus(component: desktopComponent, display: display)
    }

    /// Brings Conduit's home desktop to the front, which hides every window (or recreates the
    /// desktop as the display's home when it is gone), then raises `targets` in order, bottom
    /// first. Minimize uses it: vivo's caption `–` reorders a task to the bottom of the display,
    /// below the desktop, and Android has no shell command for that.
    public static func desktopToFront(display: Int, raising targets: [RaiseTarget]) throws -> [String] {
        guard targets.count <= maxRaise else { throw Failure.invalidArgument("window count") }
        var tokens = try startDesktop(display: display)
        for target in targets {
            tokens.append(";")
            tokens += try raise(target, display: display)
        }
        return tokens
    }

    /// Most windows one `desktopToFront` call raises (two commands each, within `maxResizeBatch`).
    public static let maxRaise = 7

    /// Brings a window to the front with its launcher intent, then puts its bounds back. OriginOS
    /// moves a freeform window by about 120 px whenever an intent brings it forward (live on
    /// V2437), which would also read as a drag to the tiler. Bounds with a negative edge (a window
    /// pushed partly off the display) are not re-sent, since `task resize` refuses them.
    public static func raise(_ target: RaiseTarget, display: Int) throws -> [String] {
        var tokens = try focusLauncher(component: target.component, display: display)
        if let b = target.bounds, b.left >= 0, b.top >= 0 {
            tokens.append(";")
            tokens += try ["cmd", "activity", "task", "resize", taskArg(target.taskId),
                           String(b.left), String(b.top), String(b.right), String(b.bottom)]
        }
        return tokens
    }

    /// A window `raise` brings forward.
    public struct RaiseTarget: Equatable, Sendable {
        /// Launcher activity of the app, or the task's base activity when it has none.
        public let component: String
        public let taskId: Int
        /// Where the window was before it was raised; `nil` leaves it where Android puts it.
        public let bounds: PixelRect?

        public init(component: String, taskId: Int, bounds: PixelRect?) {
            self.component = component
            self.taskId = taskId
            self.bounds = bounds
        }
    }

    /// Starts Conduit's desktop as the display's home (`--activityType 2`): it stays behind the
    /// app windows and has no caption bar.
    public static func startDesktop(display: Int) throws -> [String] {
        try ["cmd", "activity", "start-activity", "--display", displayArg(display), "--activityType", "2",
             "-n", desktopComponent]
    }

    /// Several `task resize` commands in one shell call. Bounds must be non-negative.
    public static func resize(_ entries: [(taskId: Int, bounds: PixelRect)]) throws -> [String] {
        guard (1...maxResizeBatch).contains(entries.count) else { throw Failure.invalidArgument("resize batch size") }
        var tokens: [String] = []
        for (i, e) in entries.enumerated() {
            guard e.bounds.left >= 0, e.bounds.top >= 0 else { throw Failure.invalidArgument("bounds") }
            if i > 0 { tokens.append(";") }
            tokens += try ["cmd", "activity", "task", "resize", taskArg(e.taskId),
                           String(e.bounds.left), String(e.bounds.top), String(e.bounds.right), String(e.bounds.bottom)]
        }
        return tokens
    }

    /// Fallback for apps whose task ignores `resize`: mark it resizeable (mode 2).
    public static func makeResizeable(taskId: Int) throws -> [String] {
        try ["cmd", "activity", "task", "resizeable", taskArg(taskId), "2"]
    }

    /// Closes a task by removing its root task.
    public static func close(rootTaskId: Int) throws -> [String] {
        try ["cmd", "activity", "stack", "remove", taskArg(rootTaskId)]
    }

    public static func key(_ key: NavigationKey, display: Int) throws -> [String] {
        try ["input", "-d", displayArg(display), "keyevent", String(key.rawValue)]
    }

    public static func resolveLauncher(package: String) throws -> [String] {
        guard AndroidName.isValidPackage(package) else { throw Failure.invalidArgument("package") }
        return ["cmd", "package", "resolve-activity", "--brief", "-a", "android.intent.action.MAIN",
                "-c", "android.intent.category.LAUNCHER", package]
    }

    // MARK: Displays

    public static func setDisplayWindowingMode(display: Int, _ mode: DisplayWindowingMode) throws -> [String] {
        try ["cmd", "window", "set-display-windowing-mode", "-d", displayArg(display), String(mode.rawValue)]
    }

    public static func getDisplayWindowingMode(display: Int) throws -> [String] {
        try ["cmd", "window", "get-display-windowing-mode", "-d", displayArg(display)]
    }

    /// Apps that lock their orientation get letterboxed instead of rotating the whole display.
    public static func ignoreOrientationRequests(display: Int) throws -> [String] {
        try ["cmd", "window", "set-ignore-orientation-request", "-d", displayArg(display), "true"]
    }

    /// `Display <id> (...)` and `layerFilter=` lines, for `SurfaceFlingerDisplays.parse`.
    public static let surfaceFlingerDisplays: [String] = [
        "dumpsys SurfaceFlinger | grep -E '^Display [0-9]+ [(]|layerFilter='",
    ]

    /// Full `adb` arguments (this one runs under `exec-out`, not `shell`): a PNG on stdout.
    public static func screencapExecOut(surfaceFlingerId: UInt64) -> [String] {
        ["exec-out", "screencap", "-d", String(surfaceFlingerId), "-p"]
    }

    /// Full `adb` arguments for the phone's own screen (display 0) as a PNG on stdout.
    public static let screencapMainDisplayExecOut: [String] = ["exec-out", "screencap", "-p"]

    // Display power commands: a running sleep or wake deadlocks with them inside vivo's display code
    // and the watchdog restarts Android's system process (V2437, 2026-12-23). Each one waits until
    // the last sleep and wake are 5 s old (one took 1.9 s to finish), and refuses if that never
    // happens. Only PC Mode and the shortcut without a mirror use them; a mirror's panel is lit by
    // `lightScreen`. The app sends them, and every wake, through one lane (`PhoneScreenPower`).
    public static let displayPowerOff = settledDisplayCommand("power-off")
    /// Android 16 replaced `power-on` with `power-reset`.
    public static let displayPowerReset = settledDisplayCommand("power-reset")
    public static let displayPowerOnLegacy = settledDisplayCommand("power-on")
    /// Longest a display power command may take, its wait included.
    public static let displayPowerTimeout: TimeInterval = 12

    private static func settledDisplayCommand(_ verb: StaticString) -> [String] {
        ["n=0; while dumpsys power | grep -E 'mLast(Wake|Sleep)Time=[0-9]+ [(][1-4]?[0-9]{1,3} ms ago' >/dev/null; do "
            + "n=$((n+1)); [ $n -ge 25 ] && { echo 'Error: the phone screen is still changing'; exit 0; }; "
            + "sleep 0.2; done; cmd display \(verb) 0"]
    }

    /// Makes sure the phone's glass is lit after a mirror, without any display power command.
    ///
    /// Asleep: the wake key and nothing else (or nothing at all). Awake: once the panel has power,
    /// a brightness step of 1, held for 0.4 s, then the user's level again. scrcpy's "on" leaves the
    /// V2437 powered but black, and only a held change lights it (manual and automatic brightness).
    /// The level is put back only if nobody changed it meanwhile.
    public static func lightScreen(wakeIfAsleep: Bool) -> [String] {
        ["if ! dumpsys power | grep 'mWakefulness=Awake' >/dev/null; then \(wakeIfAsleep ? "input keyevent 224" : ":"); exit 0; fi; "
            + "n=0; while dumpsys SurfaceFlinger | grep 'powerMode=Off' >/dev/null; do "
            + "n=$((n+1)); [ $n -ge 10 ] && { echo 'Error: the phone panel is still off'; exit 0; }; sleep 0.2; done; "
            + "L=$(settings get system screen_brightness); "
            + "case $L in ''|*[!0-9]*) echo 'Error: unknown brightness'; exit 0;; esac; "
            + "if [ $L -ge 128 ]; then N=$((L-1)); else N=$((L+1)); fi; "
            + "settings put system screen_brightness $N; sleep 0.4; "
            + "[ \"$(settings get system screen_brightness)\" = $N ] && settings put system screen_brightness $L; exit 0"]
    }
    /// Longest `lightScreen` may take, its wait for the panel included.
    public static let lightScreenTimeout: TimeInterval = 8

    /// KEYCODE_WAKEUP: wakes a sleeping phone (to its lock screen); nothing happens on one that is awake.
    public static let wakeUp: [String] = ["input", "keyevent", "224"]

    // MARK: Settings, volume, identity

    public static func getGlobal(_ setting: GlobalSetting) -> [String] {
        ["settings", "get", "global", setting.rawValue]
    }

    public static func putGlobal(_ setting: GlobalSetting, _ value: Int) throws -> [String] {
        guard (0...1_000_000).contains(value) else { throw Failure.invalidArgument("setting value") }
        return ["settings", "put", "global", setting.rawValue, String(value)]
    }

    /// Same write through the settings content provider. OriginOS 7 (Android 17) accepts
    /// `settings put` from the shell with exit 0 but never stores the value; this path still works.
    public static func insertGlobal(_ setting: GlobalSetting, _ value: Int) throws -> [String] {
        guard (0...1_000_000).contains(value) else { throw Failure.invalidArgument("setting value") }
        return ["content", "insert", "--uri", "content://settings/global",
                "--bind", "name:s:\(setting.rawValue)", "--bind", "value:s:\(value)"]
    }

    public static func deleteGlobal(_ setting: GlobalSetting) -> [String] {
        ["settings", "delete", "global", setting.rawValue]
    }

    public static let serialNumber: [String] = ["getprop", "ro.serialno"]
    public static let mediaVolumeGet: [String] = ["cmd", "media_session", "volume", "--stream", "3", "--get"]

    /// `cmd media_session volume --set` is ignored on some routes (Bluetooth A2DP); keys always work.
    public static func volumeKey(up: Bool) -> [String] {
        ["input", "keyevent", up ? "24" : "25"]
    }

    // MARK: Validation

    private static func displayArg(_ display: Int) throws -> String {
        guard displayIdRange.contains(display) else { throw Failure.invalidArgument("display id") }
        return String(display)
    }

    private static func taskArg(_ id: Int) throws -> String {
        guard taskIdRange.contains(id) else { throw Failure.invalidArgument("task id") }
        return String(id)
    }

    private static func componentArg(_ component: String) throws -> String {
        guard AndroidName.isValidComponent(component) else { throw Failure.invalidArgument("component") }
        return component
    }
}

/// How the phone's shell says no (audit 4.2: one copy of the refusal-line check).
public enum PhoneShellOutput {
    /// The first line that reports a refusal: `Error...`, `Unknown command...` or an exception.
    public static func refusal(in output: String) -> String? {
        output.split(whereSeparator: \.isNewline)
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .first { $0.hasPrefix("Error") || $0.contains("Exception") || $0.hasPrefix("Unknown command") }
    }
}
