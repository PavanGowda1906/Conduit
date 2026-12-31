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
        /// Developer options' "Force activities to be resizable": apps that refuse to be resized
        /// open as windows too.
        case forceResizableActivities = "force_resizable_activities"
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

    /// Root (`Stack` on Android 11) and task lines of `stack list` (its per-root configuration lines would push the
    /// output past 16 KiB), then the marker, then the root and child `Task{` lines of `dumpsys`.
    public static let taskSnapshot: [String] = [
        "cmd activity stack list | grep -E '^(RootTask|Stack) |^ +taskId='; echo \(PhoneTaskSnapshot.marker);"
            + " dumpsys activity activities | grep -E '^Display #|^ {2,4}[*] Task[{]'",
    ]

    /// Every open app with its display, how it is shown and what kind it is, topmost first (`ContinueHere`). The lines of
    /// each root's configuration would be hundreds of KiB: only two of its words are kept.
    public static let openApps: [String] = [
        "cmd activity stack list | grep -oE '^(RootTask|Stack) id=.*|^ +taskId=[0-9]+: [^ ]+|m(WindowingMode|ActivityType)=[a-z-]+'",
    ]

    /// What the phone shows (`frontFunctions`), whether its lock is closed, and `openApps`.
    public static let appInFront: [String] = [
        frontFunctions + "front; echo \(ContinueHere.lockMark); dumpsys trust </dev/null 2>/dev/null | grep '(current)' | "
            + "grep -oE 'deviceLocked=[01]'; echo \(ContinueHere.listMark); " + openApps[0],
    ]

    /// Moves a running app to another display of the phone. Android says nothing when it refuses: `openApps` tells.
    public static func move(rootTaskId: Int, toDisplay display: Int) throws -> [String] {
        try ["cmd", "activity", "display", "move-stack", taskArg(rootTaskId), displayArg(display)]
    }

    public static func launch(component: String, display: Int, windowingMode: DisplayWindowingMode) throws -> [String] {
        try ["cmd", "activity", "start-activity", "--display", displayArg(display),
             "--windowingMode", String(windowingMode.rawValue), "-n", componentArg(component)]
    }

    /// Dials at once, also on a dark and locked phone: Android lets its shell call (tried on simulated phones, 9 to 17). It never calls an
    /// emergency number this way; at most the phone's dial pad opens with it.
    public static func call(_ number: PhoneNumber) -> [String] {
        ["cmd", "activity", "start-activity", "-a", "android.intent.action.CALL", "-d", "tel:" + number.dial]
    }

    /// Opens Conduit on the phone with its question about contacts, in the window it may have already. The answer is the user's.
    /// Asked for as the home screen opens an app: otherwise a tap on Conduit's icon later puts a second page on top of this one.
    public static func askForContacts() -> [String] {
        ["cmd", "activity", "start-activity", "-a", "android.intent.action.MAIN", "-c", "android.intent.category.LAUNCHER", "-f", "0x34000000",
         "-n", "com.conduit.companion/.AskForContacts"]
    }

    /// Relaunching a task's launcher activity brings that task to the front.
    public static func focus(component: String, display: Int) throws -> [String] {
        try ["cmd", "activity", "start-activity", "--display", displayArg(display), "-n", componentArg(component)]
    }

    /// Brings an app's existing window to the front. The intent has the same action, category and
    /// component as the trampoline's launch, so Android reuses that task instead of stacking a
    /// second root activity on it.
    public static func focusLauncher(component: String, display: Int) throws -> [String] {
        try front(componentArg(component), display: display)
    }

    private static func front(_ component: String, display: Int) throws -> [String] {
        try ["cmd", "activity", "start-activity", "--display", displayArg(display), "-a", "android.intent.action.MAIN",
             "-c", "android.intent.category.LAUNCHER", "-n", component]
    }

    /// Opens an app as a window without the trampoline, with the intent the raises use, so Android finds
    /// the same task again. The window is as large as the display until it is resized.
    public static func launchWindow(component: String, display: Int) throws -> [String] {
        try focusLauncher(component: component, display: display)
            + ["--windowingMode", String(DisplayWindowingMode.freeform.rawValue)]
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
        var tokens = try front(listedComponentArg(target.component), display: display)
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

    /// What the desktop answers to when it can draw a picture in given colours.
    public static let desktopStyleAction = "com.conduit.companion.action.DESKTOP_STYLE"

    /// Asks which activity of the phone app does that; nothing is started. One that can answers with
    /// `desktopComponent`.
    public static let findDesktopStyle = ["cmd", "package", "resolve-activity", "--brief", "-a", desktopStyleAction,
                                          "-p", "com.conduit.companion"]

    /// The desktop on `display` redraws itself in these colours, and no window moves; one that starts later
    /// has them from the beginning. The phone remembers one look for one display id, so a look for a display
    /// that does not exist brings its own picture back.
    public static func styleDesktop(display: Int, _ wallpaper: PcModeWallpaper) throws -> [String] {
        let id = try displayArg(display)
        let colors = (wallpaper.colors ?? [0, 0, 0, 0, 0]).map { String(format: "%06x", $0) }.joined(separator: ",")
        return ["cmd", "activity", "broadcast", "-a", desktopStyleAction, "-p", "com.conduit.companion",
                "--ei", "display", wallpaper.colors == nil ? String(Int32.max) : id, "--es", "colors", colors]
    }

    public static let desktopIconsAction = "com.conduit.companion.action.DESKTOP_ICONS"

    /// Most windows one request names (the companion reads no more).
    static let maxIconWindows = 64

    /// An app on the phone without icons does not answer; see `DesktopIconsAnswer`.
    public static func desktopIcons(_ request: DesktopIconsRequest) throws -> [String] {
        func name(_ package: String) throws -> String {
            guard AndroidName.isValidPackage(package) else { throw Failure.invalidArgument("package") }
            return package
        }
        let what: [String]
        switch request {
        case .show(let display): what = try ["show", "--ei", "display", displayArg(display)]
        case .hide: what = ["hide"]
        case .replace(let packages):
            guard !packages.isEmpty else { throw Failure.invalidArgument("no packages") }
            what = try ["replace", "--es", "packages", packages.map(name).joined(separator: ",")]
        case .add(let package): what = try ["add", "--es", "packages", name(package)]
        case .remove(let package): what = try ["remove", "--es", "packages", name(package)]
        case .windows(let windows):
            let all = try windows.prefix(maxIconWindows).map { w in
                try "\(name(w.package)):\(w.bounds.left):\(w.bounds.top):\(w.bounds.right):\(w.bounds.bottom)"
            }
            // The shell would drop an empty word.
            what = ["windows", "--es", "windows", all.isEmpty ? "none" : all.joined(separator: ",")]
        }
        return ["cmd", "activity", "broadcast", "-a", desktopIconsAction, "-p", "com.conduit.companion", "--es", "do"] + what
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
    /// A phone that folds has two panels, and one of them is always off: only all of them off is dark.
    /// Android 9 and 10 write the panel's power as a number.
    public static func lightScreen(wakeIfAsleep: Bool) -> [String] {
        ["if ! dumpsys power | grep 'mWakefulness=Awake' >/dev/null; then \(wakeIfAsleep ? "input keyevent 224" : ":"); exit 0; fi; "
            + "P=$(dumpsys SurfaceFlinger --display-id | grep -c '(HWC display '); [ $P -ge 1 ] || P=1; "
            + "n=0; while [ $(dumpsys SurfaceFlinger | grep -cE 'powerMode=(Off|0)') -ge $P ]; do "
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

    // MARK: Double-tap (vivo)

    /// 1: a double-tap on the home screen puts the phone to sleep. The launcher obeys a shell write
    /// at once. Other brands do not have it (`null`).
    static let doubleTapSetting = "vivo_dblclick_to_off_screen"
    /// Holds the process id of the watcher that owns the setting; gone after a restart.
    public static let doubleTapOwnerProperty = "debug.conduit.tap"

    /// The phone's serial number, then the setting.
    public static let readDoubleTap: [String] = ["getprop ro.serialno; settings get system \(doubleTapSetting)"]

    /// Switches the setting off, prints `HELD`, then prints `TAP2` for a double-tap on the home
    /// screen and `WAKE` for one on the dark glass, until its input closes. Then it switches the
    /// setting back on, unless a newer watcher owns it. That also happens when the link or the Mac
    /// is gone: adbd closes the input and sends SIGHUP, which is ignored so the last step still
    /// runs. `HELD` is written by a child, because writing to a lost link kills the writer; and only
    /// SIGKILL ends a `getevent` that is still being started (mksh loses a SIGTERM then).
    ///
    /// The touches never leave the phone: `getevent` is read there and only those two words are sent.
    /// Whether home is in front is asked there too, when the first tap lands and again after the
    /// second: two quick taps can close an app or open one. The Mac would ask too late to tell.
    public static func holdDoubleTap(serialNo: String) throws -> [String] {
        let reader = "{ getevent -lt $D & G=$!; (read x <&3; kill -9 $G) >/dev/null 2>&1 & R=$!; wait $G; kill -9 $R; } 2>/dev/null"
        let judge = "while read w; do case $w in DOWN) H=; at_home </dev/null && H=1;; "
            + "TAP2) [ \"$H\" ] && still_home </dev/null && echo TAP2; H=;; WAKE) echo WAKE;; esac; done"
        return [try onlyOn(serialNo) + homeChecks + "trap '' HUP; exec 3<&0; K=\(doubleTapSetting); O=\(doubleTapOwnerProperty); "
            + "setprop $O $$; settings put system $K 0; "
            + "[ \"$(settings get system $K)\" = 0 ] || { echo 'Error: the setting did not change'; exit 0; }; (echo HELD); "
            + "D=$(getevent -pl 2>/dev/null | awk '/^add device/{d=$4} /name:/&&/\"vivo_ts\"/{print d}'); "
            + "if [ -n \"$D\" ]; then \(reader) | awk '\(tapFilter)' | \(judge); else read x <&3; fi; "
            + "if [ \"$(getprop $O)\" = $$ ]; then settings put system $K 1; setprop $O ''; fi; exit 0"]
    }

    /// `getevent -lt` lines in; out: `DOWN` when a finger lands that may begin a double-tap, `TAP2`
    /// when its second tap lifts, `WAKE`. Timed by the kernel's stamps, because lines can arrive
    /// late. An axis is only sent when it changed. x0, y0: where the finger came down; px, py: the
    /// same for the first tap. A contact that moves, lasts, or reports beside another finger is not a
    /// tap. Limits: 0.3 s per tap, 0.35 s between two, positions at a tenth of a pixel. Only a touch
    /// after a 0.35 s rest can be the first: `DOWN` costs a `dumpsys`, too much for every key typed.
    private static let tapFilter = #"""
    function h(s,i,v){v=0;for(i=1;i<=length(s);i++)v=v*16+index("0123456789abcdef",substr(s,i,1))-1;return v}
    function far(a,b,m){return a-b>m||b-a>m}
    function say(w){print w;fflush()}
    {gsub(/[\[\]]/,"")}
    $3=="KEY_WAKEUP"&&$4=="DOWN"{say("WAKE");next}
    $3=="ABS_MT_SLOT"{slot=h($4);if(slot){ok=0;last=0};next}
    slot{next}
    $3=="ABS_MT_TRACKING_ID"&&$4!="ffffffff"{t=$1;ok=1;fresh=1;first=0;second=0;next}
    $3=="ABS_MT_TRACKING_ID"{tap=ok&&$1-t<=0.3;last=0;if(tap&&second)say("TAP2");if(tap&&first){last=$1;px=x0;py=y0};ok=0;end=$1;next}
    $3=="ABS_MT_POSITION_X"{x=h($4)}
    $3=="ABS_MT_POSITION_Y"{y=h($4)}
    $3=="SYN_REPORT"&&ok{if(!fresh){if(far(x,x0,400)||far(y,y0,400))ok=0;next}
    x0=x;y0=y;fresh=0;if(last&&t-last<=0.35&&!far(x0,px,1500)&&!far(y0,py,1500))second=1;else if(t-end>0.35){first=1;say("DOWN")}}
    """#

    /// Switches the setting back on; for a watcher that could not do it itself.
    public static func giveBackDoubleTap(serialNo: String) throws -> [String] {
        [try onlyOn(serialNo) + "settings put system \(doubleTapSetting) 1; "
            + "[ \"$(settings get system \(doubleTapSetting))\" = 1 ] || echo 'Error: the setting did not change'; exit 0"]
    }

    /// `at_home`: the launcher is in front, with nothing over it (the shade takes the focus).
    /// `still_home`: also a moment later, so the tap opened nothing; the phone is awake, and the
    /// setting is really off. With the setting on the launcher is putting the phone to sleep: leave
    /// the panel be. vivo prints `Window{... com.bbk.launcher2.Launcher type=1 }`.
    private static let homeChecks =
        "at_home() { [ \"$(dumpsys window displays | grep -cE '(mCurrentFocus=Window|mFocusedApp=ActivityRecord)[{][^}]* "
            + "com[.]android[.]launcher3/com[.]bbk[.]launcher2[.]Launcher[ }]')\" -ge 2 ]; }; "
            + "still_home() { sleep 0.3 & W=$!; [ \"$(settings get system \(doubleTapSetting))\" = 0 ] && "
            + "dumpsys power | grep 'mWakefulness=Awake' >/dev/null && wait $W && at_home; }; "

    private static func onlyOn(_ serialNo: String) throws -> String {
        guard FreeformSettingsPlan.isValidSerialNo(serialNo) else { throw Failure.invalidArgument("serial number") }
        return "[ \"$(getprop ro.serialno)\" = '\(serialNo)' ] || { echo 'Error: another phone'; exit 0; }; "
    }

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

    /// The media volume of the output in use. Unlike `media_session volume --set` this also works on
    /// OriginOS, which ignores volume changes by apps in the background.
    public static func setMediaVolume(_ level: Int) throws -> [String] {
        guard (0...1_000).contains(level) else { throw Failure.invalidArgument("volume") }
        return ["cmd", "audio", "set-volume", "3", String(level)]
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

    /// Also an inner class, in quotes: the device shell would expand its `$`. The check lets no quote through.
    private static func listedComponentArg(_ component: String) throws -> String {
        guard AndroidName.isListedComponent(component) else { throw Failure.invalidArgument("component") }
        return component.contains("$") ? "'\(component)'" : component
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
            .first { $0.hasPrefix("Error") || $0.contains("Exception") || $0.hasPrefix("Security exception") || isUnknown($0) }
    }

    /// The phone's shell does not know the command at all (an older Android release).
    public static func isUnknown(_ line: String) -> Bool {
        ["Unknown command", "No shell command implementation", "cmd: Can't find service"].contains { line.hasPrefix($0) }
    }

    /// No app on the phone does such a thing.
    public static func isUnresolved(_ line: String) -> Bool { line.contains("unable to resolve Intent") }

    /// The app has no such activity (any more). `Error type 3` comes first, the sentence after it.
    public static func isMissingActivity(_ line: String) -> Bool {
        line == "Error type 3" || (line.hasPrefix("Error: Activity class {") && line.hasSuffix("does not exist."))
    }
}
