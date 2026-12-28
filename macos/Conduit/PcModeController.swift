import AppKit
import ConduitHelpers
import ConduitScrcpy

/// Owns the PC Mode session: phone setup and teardown, the scrcpy virtual display sized for the
/// chosen Mac screen, and the live list of windows on it. Every PC Mode button (Home tile, Mirror &
/// Camera card, menu bar) goes through `toggle()`.
///
/// The display runs without system decorations (and with forced desktop decorations turned off
/// for the session), so vivo's launcher never starts on it: at sizes above 1080p it crash-loops
/// there, which takes the phone's gesture navigation down with it. Conduit's desktop is started
/// as the display's home instead, and apps open from it as freeform windows.
@MainActor
final class PcModeController {
    static let windowTitle = ConduitWindowTitle.pcMode
    static let settingsKey = DefaultsKey.pcModeOptions.rawValue
    /// H.264: scrcpy decodes in software on the Mac, and H.264 costs far less CPU than H.265 at
    /// desktop sizes. The Wi-Fi bridge caps this at 8 Mbit/s.
    static let codec = ScrcpyVideoCodec.h264
    static let bitRate = 16_000_000
    static let maxFPS = 60

    private(set) var phase: PcModePhase = .idle
    /// App windows on the PC Mode display, top first.
    private(set) var windows: [PhoneTask] = []
    private(set) var lastError: String?
    /// The phone still holds PC Mode's settings (or its screen off) because the last restore did
    /// not finish (R-31). Shown on the PC Mode card with a Restore Now action; nil when clean.
    var pendingRestore: SettingsRestoreOutcome? { restoreNotice.pending }
    private var restoreNotice = RestoreNotice()
    /// Placement of the running session's window and taskbar strip.
    private(set) var plan: DesktopDisplayPlan?
    /// The screen this session's plan was made for (R-35).
    private var sessionScreen: DesktopScreenIdentity?
    var settings: PcModeSettings {
        didSet {
            guard settings != oldValue else { return }
            Self.saveSettings(settings)
            onChange?()
        }
    }
    /// The desktop's picture. A running one changes at once.
    var wallpaper = UserDefaults.standard.string(forKey: DefaultsKey.pcModeWallpaper.rawValue)
        .flatMap(PcModeWallpaper.init) ?? .clock {
        didSet {
            UserDefaults.standard.set(wallpaper.rawValue, forKey: DefaultsKey.pcModeWallpaper.rawValue)
            onChange?()
            // The same one again as well: the phone may have missed it.
            guard phase.display != nil else { return }
            let picture = wallpaper
            perform("Could not change the wallpaper") { tasks, serial, display in
                try await tasks.style(serial: serial, display: display, picture)
            }
        }
    }
    /// App icons on the desktop.
    let desktopIcons: PcModeDesktopIcons
    /// The phone app of this session can draw other pictures than its first.
    private(set) var canChangeWallpaper = false
    /// The settings guard knows whether adaptive brightness was on; the session's end turns it on again.
    var adaptiveNoted = false
    var onChange: (() -> Void)?
    /// A taskbar, tiling or Quick Settings action failed: the taskbar shows `message` as a toast,
    /// so a failed click never looks like a dead one.
    var onActionError: ((String) -> Void)?
    /// Called after every successful window poll (changed or not) with the poll's windows and the
    /// time the poll started, so the tiler can tell applied resizes from ignored ones.
    var onWindowsChanged: (([PhoneTask], Date) -> Void)?

    private let scrcpy: ScrcpySessionManager
    private let tasks: PhoneTaskClient
    let freeform = FreeformSettingsGuard.shared
    private var serial: String?
    /// The running session's display id (also known while stopping).
    private var lastDisplayId: Int?
    private var pollTask: Task<Void, Never>?
    /// Fast polls left after an action, so new windows show up quickly.
    private var burstPolls = 0
    private var pollErrorShown = false
    /// `lastError` holds a failed taskbar action; the next successful one clears it.
    private var actionErrorShown = false
    /// Crash-recovery restore of an earlier session's phone setting.
    private var recoveryTask: Task<Void, Never>?
    private var lastRecoveryAttempt: Date?
    /// Screen Off requests run one after another, in click order. Not cancelled at stop: the
    /// restore waits for it, so it sees the journal flag a request in flight sets.
    private let screenOffQueue = SerialTaskQueue()
    private var screenOffRequest = 0
    /// Screen Off powered the display down; only a display power command undoes that.
    private var displayPoweredOff = false
    /// Window actions (focus, minimize, resize, launch, ...) reach the phone in click order. A new
    /// queue per session: stopping cancels the old one, so queued actions never reach a destroyed
    /// display or the next session (R-32).
    private var actions = SerialTaskQueue()
    /// R-36: PC Mode leaves `.launching` only when scrcpy reports its display; this ends a launch
    /// that never does.
    private var launchDeadline: Task<Void, Never>?
    private var launchToken: UInt64 = 0
    /// The desktop was started as the display's home; from then on polls check it stays that way.
    private var desktopReady = false
    /// Set when the display can't be told to open windows (before Android 13).
    private var oldPhone: OldPhoneWindows?
    private static let keepUnlocked = "Keep the phone unlocked: its lock screen covers PC Mode too."
    private static let fullScreenOnly = "This phone opens apps full screen in PC Mode. Apps as windows are sure to work from Android 13. " + keepUnlocked
    private var desktopUnhealthyPolls = 0
    private var desktopRepair: Task<Void, Never>?
    private var lastDesktopRepair: Date?

    /// Quick Settings' Screen Off: the phone's own display is powered off while PC Mode runs. Set
    /// as soon as it is asked for; a failed request puts it back.
    /// Shared with the Mirror shortcut (R-33): one flag, one journal.
    var isScreenOff: Bool { PhoneScreenPower.shared.isOff }
    /// Lights the panel if the Mirror darkened it. Set by AppDelegate.
    var lightMirrorPanel: (() -> Bool)?
    /// Largest screenshot Conduit takes from the phone (the clipboard's own cap).
    nonisolated static let maxScreenshotBytes = 16 * 1024 * 1024

    init(scrcpy: ScrcpySessionManager) {
        self.scrcpy = scrcpy
        settings = Self.loadSettings()
        let tasks = PhoneTaskClient()
        self.tasks = tasks
        desktopIcons = PcModeDesktopIcons(tasks: tasks)
        desktopIcons.onChange = { [weak self] in self?.onChange?() }
        desktopIcons.onError = { [weak self] in self?.onActionError?($0) }
    }

    var isActive: Bool { phase.isActive }
    var display: VirtualDisplayInfo? { phase.display }
    /// adb serial of the session, only while it is running.
    var sessionSerial: String? { phase.display == nil ? nil : serial }
    /// The PC Mode display id, only while running.
    var displayId: Int? { phase.display?.displayId }

    /// "Display #42 · 2928 × 1744 · 320 dpi · 2 windows" while running.
    var statusLine: String? {
        switch phase {
        case .idle: return nil
        case .preparing: return "Preparing the phone…"
        case .launching: return "Starting the virtual display…"
        case .stopping: return "Stopping…"
        case .running(let d):
            let n = windows.count
            return "Display #\(d.displayId) · \(d.width) × \(d.height) · \(d.dpi) dpi · \(n) window\(n == 1 ? "" : "s")"
        }
    }

    func toggle() {
        if isActive { stop() } else { start() }
    }

    func start() {
        guard phase == .idle else { return }
        guard let serial = AdbTarget.shared.streamingSerial else {
            lastError = "Connect your phone over USB or Wireless scrcpy first"
            onChange?()
            return
        }
        // Before anything changes on the phone.
        if let sdk = scrcpy.phoneSdk(), sdk < ScrcpyNeeds.ownDisplay {
            lastError = "PC Mode needs Android 10 or later on the phone. Mirror works."
            onChange?()
            return
        }
        guard let plan = previewPlan() else {
            lastError = "This screen is too small for PC Mode"
            onChange?()
            return
        }
        lastError = nil
        windows = []
        lastDisplayId = nil
        self.serial = serial
        self.plan = plan
        sessionScreen = chosenScreen().map(Self.identity(of:))
        transition(.start)
        Task { await launch(serial: serial, plan: plan) }
    }

    func stop() {
        switch phase {
        case .preparing:
            // launch() sees the stop once the phone setup returns and unwinds from there.
            transition(.stop)
        case .launching, .running:
            transition(.stop)
            Task { await teardown() }
        case .idle, .stopping:
            break
        }
    }

    /// scrcpy exited without `stop()`: the window was closed, the phone unplugged, or it failed.
    func sessionEnded() {
        switch phase {
        case .launching, .running:
            transition(.stop)
            stopPolling()
            Task { await finishSession() }
        case .idle, .preparing, .stopping:
            break
        }
    }

    /// Replays a journal an earlier session left behind (crash, unplugged mid-session) once the
    /// phone is reachable again.
    func recoverIfNeeded() {
        guard phase == .idle, recoveryTask == nil, FreeformSettingsGuard.hasPendingRestore,
              let serial = AdbTarget.shared.streamingSerial, restoreNotice.shouldCheck(serial) else { return }
        // A journal for a phone that is not connected stays put; retry at most every 30 s.
        if let last = lastRecoveryAttempt, Date().timeIntervalSince(last) < 30 { return }
        lastRecoveryAttempt = Date()
        recoveryTask = Task {
            let outcome = await freeform.restore(serial: serial)
            publishRestore { $0.checked(outcome, on: serial) }
            recoveryTask = nil
        }
    }

    /// The PC Mode card's Restore Now: replays the journal on the phone that is connected now.
    func restoreNow() {
        guard phase == .idle, recoveryTask == nil else { return }
        guard let serial = AdbTarget.shared.streamingSerial else {
            lastError = "Connect your phone over USB or Wireless scrcpy, then use Restore Now."
            onChange?()
            return
        }
        lastRecoveryAttempt = Date()
        recoveryTask = Task {
            let outcome = await freeform.restore(serial: serial)
            publishRestore { $0.checked(outcome, on: serial) }
            recoveryTask = nil
        }
    }

    /// R-31: a restore's outcome is shown, never discarded. A pending restore is retried every
    /// 30 s while a phone is reachable (`recoverIfNeeded` checks which one).
    private func publishRestore(_ change: (inout RestoreNotice) -> Void) {
        let shown = pendingRestore
        change(&restoreNotice)
        if let pending = pendingRestore {
            lastError = pending.message
            scheduleRestoreRetry()
        } else {
            restoreRetry?.cancel()
            restoreRetry = nil
            guard let shown else { return }
            if lastError == shown.message { lastError = nil }
        }
        onChange?()
    }

    private var restoreRetry: Task<Void, Never>?

    private func scheduleRestoreRetry() {
        restoreRetry?.cancel()
        restoreRetry = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(31)) } catch { return }
            guard let self, self.pendingRestore != nil else { return }
            self.restoreRetry = nil
            self.recoverIfNeeded()
            // No phone reachable right now: keep trying while the message is shown.
            if self.recoveryTask == nil, self.pendingRestore != nil { self.scheduleRestoreRetry() }
        }
    }

    /// App termination (scrcpy already got SIGTERM): put the phone setting back, best effort.
    func terminateNow() {
        stopPolling()
        guard FreeformSettingsGuard.hasPendingRestore,
              let serial = serial ?? AdbTarget.shared.streamingSerial else { return }
        FreeformSettingsGuard.restoreBlocking(serial: serial)
    }

    /// Asks for a few fast polls (after a launch or any window action).
    func refreshSoon() {
        burstPolls = 4
    }

    // MARK: Window actions (taskbar, tiling)

    /// Brings `window` to the front with its app's launcher intent (the trampoline's intent shape),
    /// or the same MAIN/LAUNCHER intent on the task's base component when the app has no launcher
    /// activity, so a focus never stacks a second root activity on the task.
    func focus(_ window: PhoneTask) {
        perform("Could not focus the window") { tasks, serial, display in
            try await tasks.focusWindow(serial: serial, window: window, display: display)
        }
    }

    /// Hides `window` behind the desktop, as the caption's `–` does on OriginOS: the desktop comes
    /// to the front and every other visible window is raised again in its old order. Clicking the
    /// app in the taskbar (focus) restores it.
    func minimize(_ window: PhoneTask) {
        let others = windows.filter { $0.isVisible && $0.taskId != window.taskId }
        perform("Could not minimize the window") { tasks, serial, display in
            try await tasks.minimize(serial: serial, display: display, raising: others)
        }
    }

    func close(_ window: PhoneTask) {
        let root = window.rootTaskId
        perform("Could not close the window") { tasks, serial, _ in
            try await tasks.close(serial: serial, rootTaskId: root)
        }
    }

    /// Android Back on the PC Mode display (`input -d <id> keyevent 4`).
    func back() {
        perform("Back did not reach the phone") { tasks, serial, display in
            try await tasks.back(serial: serial, display: display)
        }
    }

    /// Brings Conduit's desktop to the front, which hides the windows (G7).
    func showDesktop() {
        perform("Could not show the desktop") { tasks, serial, display in
            try await tasks.showDesktop(serial: serial, display: display)
        }
    }

    /// Opens `package` as a freeform window through the trampoline, at `bounds` or cascaded.
    func launch(package: String, bounds: PixelRect?) {
        oldPhone?.opening(package)
        perform("Could not open the app") { tasks, serial, display in
            try await tasks.launchWithBounds(serial: serial, package: package, display: display, bounds: bounds)
        }
    }

    /// One batched `task resize` call. `completion` runs on the main actor once the call finished.
    func resize(_ entries: [(taskId: Int, bounds: PixelRect)], completion: (@MainActor (Bool) -> Void)? = nil) {
        guard !entries.isEmpty else {
            completion?(true)
            return
        }
        perform("Could not arrange the windows", completion: completion) { tasks, serial, _ in
            try await tasks.resize(serial: serial, entries: entries)
        }
    }

    func makeResizeable(taskId: Int, completion: (@MainActor (Bool) -> Void)? = nil) {
        perform("Could not make the window resizable", completion: completion) { tasks, serial, _ in
            try await tasks.makeResizeable(serial: serial, taskId: taskId)
        }
    }

    /// Runs `op` off the main actor against the running session, after every action asked for
    /// before it (a focus must reach the phone before the snap or maximize resize that follows it).
    /// Failures land in `lastError` and the taskbar toast.
    private func perform(_ failure: String, completion: (@MainActor (Bool) -> Void)? = nil,
                         _ op: @escaping @Sendable (PhoneTaskClient, String, Int) async throws -> Void) {
        guard let serial = sessionSerial, let display = displayId else {
            completion?(false)
            return
        }
        let tasks = self.tasks
        actions.enqueue({ [weak self] in
            // The session that queued it must still own the display (R-32).
            guard let self, !Task.isCancelled, self.phase.display?.displayId == display else {
                completion?(false)
                return
            }
            var ok = true
            do {
                try await op(tasks, serial, display)
            } catch {
                ok = false
                self.actionFinished(error: "\(failure): \(error.localizedDescription)", display: display)
            }
            if ok { self.actionFinished(error: nil, display: display) }
            self.refreshSoon()
            completion?(ok)
        }, onDrop: { completion?(false) })
    }

    /// Stop or an unexpected end: queued window actions are dropped (their completions get
    /// `false`) and the next session gets a fresh queue.
    private func cancelQueuedActions() {
        actions.cancelAll()
        actions = SerialTaskQueue()
    }

    private func actionFinished(error: String?, display: Int) {
        guard phase.display?.displayId == display else { return }
        if let error {
            lastError = error
            actionErrorShown = true
            onChange?()
            onActionError?(error)
        } else if actionErrorShown {
            actionErrorShown = false
            lastError = nil
            onChange?()
        }
    }

    // MARK: Quick Settings (screen, screenshot, volume)

    /// Powers the phone's own display off (`cmd display power-off 0`) or back on (`power-reset 0`,
    /// `power-on 0` before Android 16) while the PC Mode display keeps streaming (G9). The power-off
    /// is journaled first, so stop, an unexpected exit, quit and the next launch all turn the
    /// display back on. `completion` gets nil or a short error.
    func setScreenOff(_ on: Bool, completion: (@MainActor (String?) -> Void)? = nil) {
        guard let serial = sessionSerial, let display = displayId else {
            completion?("PC Mode is not running")
            return
        }
        guard on != isScreenOff else {
            completion?(nil)
            return
        }
        // A Mirror that runs too may have darkened the panel; no display power command lights that.
        if !on, !displayPoweredOff, lightMirrorPanel?() == true {
            completion?(nil)
            return
        }
        PhoneScreenPower.shared.isOff = on
        screenOffRequest += 1
        let request = screenOffRequest
        onChange?()
        screenOffQueue.enqueue { [weak self] in
            // A stop that came first has already put the display back; do not turn it off again.
            guard let running = self?.phase.display, running.displayId == display else {
                completion?(nil)
                return
            }
            var failure: String?
            do {
                if on { self?.displayPoweredOff = true }
                try await PhoneScreenPower.apply(off: on, serial: serial)
                if !on {
                    self?.displayPoweredOff = false
                    // Both may have been dark: the panel can only be lit once it has power.
                    _ = self?.lightMirrorPanel?()
                }
            } catch {
                failure = "\(on ? "Could not turn the phone screen off" : "Could not turn the phone screen on"): \(error.localizedDescription)"
            }
            if let failure, let self, self.phase.display?.displayId == display {
                if request == self.screenOffRequest { PhoneScreenPower.shared.isOff = !on }
                self.lastError = failure
                self.actionErrorShown = true
                self.onChange?()
            }
            completion?(failure)
        }
    }

    /// Copies the PC Mode display to the Mac clipboard: a SurfaceFlinger capture of the virtual
    /// display (`screencap -d <SurfaceFlinger id> -p` over `exec-out`, G8) checked to be a PNG, or,
    /// when that fails, macOS `screencapture` of the scrcpy window. Both write only to the
    /// pasteboard through `ClipboardController.copyImageToPasteboard` (so Auto-Sync does not send it
    /// to the phone); image bytes are never logged or written to disk. Returns nil or a short error.
    func copyScreenshot(to clipboard: ClipboardController) async -> String? {
        guard let serial = sessionSerial, let display = displayId else { return "PC Mode is not running" }
        if let png = await Self.captureDisplayPNG(serial: serial, display: display),
           clipboard.copyImageToPasteboard(mime: "image/png", bytes: png) {
            return nil
        }
        // Fallback: the scrcpy window itself, through the macOS clipboard. Without Screen Recording
        // access screencapture still succeeds but copies only the wallpaper, so check first.
        if let pid = scrcpy.pid(for: .desktop), let window = await ScrcpyWindowLocator.locate(pid: pid) {
            guard CGPreflightScreenCaptureAccess() else {
                return "The phone could not capture the screen. To capture the PC Mode window instead, allow Conduit under System Settings › Privacy & Security › Screen Recording."
            }
            // screencapture writes the general pasteboard itself; Clipboard Sync must not send that
            // write to the phone before Conduit records the image as its own.
            clipboard.beginExternalPasteboardWrite()
            defer { clipboard.endExternalPasteboardWrite() }
            let pasteboard = NSPasteboard.general
            let before = pasteboard.changeCount
            if await MacWindowCapture.copyToPasteboard(windowID: window.windowID), pasteboard.changeCount != before {
                if let png = pasteboard.data(forType: .png), clipboard.copyImageToPasteboard(mime: "image/png", bytes: png) {
                    return nil
                }
                if let tiff = pasteboard.data(forType: .tiff), clipboard.copyImageToPasteboard(mime: "image/tiff", bytes: tiff) {
                    return nil
                }
            }
        }
        return "Could not capture the PC Mode screen"
    }

    /// The display's PNG straight from SurfaceFlinger, in memory. `nil` unless adb exited cleanly
    /// with a complete PNG (signature and IHDR checked).
    nonisolated private static func captureDisplayPNG(serial: String, display: Int) async -> Data? {
        await PhoneTaskClient.capturePNG(serial: serial, display: display, maxBytes: maxScreenshotBytes)
    }

    /// Media volume (`cmd media_session volume --stream 3 --get`), or nil when it can't be read.
    func volumeLevel() async -> MediaVolume? {
        guard let serial = sessionSerial else { return nil }
        guard let out = try? await PhoneShell.run(serial: serial, PhoneShellCommand.mediaVolumeGet, timeout: 3) else { return nil }
        return MediaVolume.parse(out)
    }

    // MARK: Quick Settings (phone system controls)

    /// The session reaches the phone over the encrypted Wi-Fi bridge, so turning the phone's Wi-Fi
    /// off (or airplane mode on) would end it.
    var isWirelessSession: Bool {
        sessionSerial.map(WirelessScrcpy.isBridgeSerial) ?? false
    }

    /// Wi-Fi, mobile data, Bluetooth, airplane mode, ringer, Do Not Disturb and location in one
    /// round trip, or nil when the phone could not be read.
    func systemState() async -> PhoneSystemState? {
        guard let serial = sessionSerial else { return nil }
        return try? await tasks.systemState(serial: serial)
    }

    func setSystemToggle(_ toggle: PhoneSystemToggle, on: Bool) async throws {
        guard let serial = sessionSerial else { throw PhoneShellError.failed("PC Mode is not running") }
        try await tasks.setSystemToggle(serial: serial, toggle, on: on)
    }

    func setRinger(_ mode: PhoneRingerMode) async throws {
        guard let serial = sessionSerial else { throw PhoneShellError.failed("PC Mode is not running") }
        try await tasks.setRinger(serial: serial, mode)
    }

    // MARK: Screens and plan

    /// The plan for the current settings (or another resolution) on the chosen screen.
    func previewPlan(resolution: PcModeSettings.Resolution? = nil) -> DesktopDisplayPlan? {
        guard let screen = chosenScreen(), let primary = NSScreen.screens.first else { return nil }
        return DesktopDisplayPlanner.plan(
            resolution: resolution ?? settings.resolution, density: settings.density, style: settings.style,
            screen: DesktopScreenGeometry(frame: screen.frame, visibleFrame: screen.visibleFrame,
                                          backingScale: screen.backingScaleFactor),
            primaryScreenHeight: primary.frame.height
        )
    }

    /// R-35: the screens still give the plan this session was started with.
    func screenLayoutStillMatchesPlan() -> Bool {
        plan != nil && DesktopDisplayPlanner.stillMatches(sessionScreen: sessionScreen,
                                                          currentScreens: NSScreen.screens.map(Self.identity(of:)))
    }

    /// Ends the session with a message for the PC Mode card (R-35).
    func stop(reason: String) {
        lastError = reason
        onChange?()
        stop()
    }

    func chosenScreen() -> NSScreen? {
        if let id = settings.screenID, let s = NSScreen.screens.first(where: { Self.screenID(of: $0) == id }) { return s }
        return NSScreen.main ?? NSScreen.screens.first
    }

    static func identity(of screen: NSScreen) -> DesktopScreenIdentity {
        DesktopScreenIdentity(id: screenID(of: screen), frame: screen.frame, backingScale: screen.backingScaleFactor)
    }

    nonisolated static func screenID(of screen: NSScreen) -> UInt32? {
        (screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber)?.uint32Value
    }

    // MARK: Lifecycle

    private func launch(serial: String, plan: DesktopDisplayPlan) async {
        await recoveryTask?.value
        do {
            try await freeform.prepare(serial: serial)
        } catch {
            lastError = "Could not enable desktop windows on the phone: \(error.localizedDescription)"
            let outcome = await freeform.restore(serial: serial)
            transition(phase == .stopping ? .ended : .failed)
            publishRestore { $0.sessionEnded(outcome) }
            return
        }
        guard phase == .preparing else {
            let outcome = await freeform.restore(serial: serial)
            transition(.ended)
            publishRestore { $0.sessionEnded(outcome) }
            return
        }
        transition(.prepared)
        let config = ScrcpyConfig(mode: .desktop(desktopOptions(plan)), serial: serial, windowTitle: Self.windowTitle)
        do {
            try await scrcpy.start(.desktop, config: config) { [weak self] info in
                self?.displayReady(info)
            }
            armLaunchDeadline()
        } catch {
            lastError = error.localizedDescription
            let outcome = await freeform.restore(serial: serial)
            transition(phase == .stopping ? .ended : .failed)
            publishRestore { $0.sessionEnded(outcome) }
        }
    }

    /// R-36: scrcpy must report the PC Mode display within `LaunchDeadline.pcModeDisplay`;
    /// otherwise (a changed log line, the Homebrew fallback binary) the launch is reported and stopped.
    private func armLaunchDeadline() {
        launchDeadline?.cancel()
        launchToken &+= 1
        let token = launchToken
        launchDeadline = Task { [weak self] in
            do { try await Task.sleep(for: LaunchDeadline.pcModeDisplay) } catch { return }
            guard let self,
                  LaunchDeadline.hasExpired(stillLaunching: self.phase == .launching,
                                            launchToken: token, currentToken: self.launchToken) else { return }
            self.launchDeadline = nil
            self.lastError = "scrcpy did not report the PC Mode display. PC Mode was stopped; try again, or reinstall Conduit's scrcpy."
            self.stop()
        }
    }

    /// scrcpy starts again with another video encoder: the display and its windows are gone, and
    /// `displayReady` comes once more.
    func displayRestarting() {
        guard phase.isActive, phase != .stopping else { return }
        stopPolling()
        desktopReady = false
        desktopIcons.end()
        windows = []
        transition(.restarting)
        armLaunchDeadline()
    }

    private func disarmLaunchDeadline() {
        launchDeadline?.cancel()
        launchDeadline = nil
        launchToken &+= 1
    }

    private func displayReady(_ info: VirtualDisplayInfo) {
        guard phase == .launching, let serial else { return }
        disarmLaunchDeadline()
        lastDisplayId = info.displayId
        transition(.displayReady(info))
        let picture = wallpaper
        startPolling(serial: serial, display: info.displayId)
        Task {
            do {
                let (freeform, styled) = try await tasks.prepareDesktop(serial: serial, display: info.displayId,
                                                                        wallpaper: picture)
                if phase.display?.displayId == info.displayId {
                    desktopReady = true
                    canChangeWallpaper = styled
                    // The phone app opens its icons itself, which such a phone refuses.
                    if freeform { desktopIcons.begin(serial: serial, display: info.displayId) }
                    onChange?()
                }
                oldPhone = freeform ? nil : OldPhoneWindows()
                if !freeform {
                    lastError = Self.keepUnlocked
                    onChange?()
                }
            } catch {
                lastError = "Could not start the Conduit desktop on the PC Mode display: \(error.localizedDescription)"
                onChange?()
            }
            refreshSoon()
        }
    }

    private func teardown() async {
        stopPolling()
        cancelQueuedActions()
        desktopIcons.end()
        desktopReady = false
        // A repair in flight must not start the desktop again after it was closed below.
        await desktopRepair?.value
        // Close the desktop first, so "Move Apps to Phone" never moves it onto the phone screen.
        if let serial, let display = phase.display?.displayId ?? lastDisplayId {
            try? await tasks.removeDesktops(serial: serial, display: display)
        }
        await scrcpy.stopAndWait(sessionKey: .desktop)
        await finishSession()
    }

    /// After scrcpy is gone: phone settings back, and any desktop that still reached the phone
    /// (window closed while apps were moved there, or a crash) closed.
    private func finishSession() async {
        cancelQueuedActions()
        // A Screen Off request still in flight lands before the restore, so the restore sees its flag.
        await screenOffQueue.waitUntilIdle()
        var outcome = SettingsRestoreOutcome.clean
        if let serial {
            // Leaving PC Mode never leaves the phone asleep (a double-tap or the power button). The
            // restore's display power command then waits until that wake has settled.
            await PhoneScreenPower.wake(serial: serial)
            outcome = await freeform.restore(serial: serial)
            try? await tasks.removeDesktops(serial: serial, display: 0)
        }
        windows = []
        transition(.ended)
        publishRestore { $0.sessionEnded(outcome) }
    }

    private func transition(_ event: PcModePhase.Event) {
        let next = phase.handling(event)
        guard next != phase else { return }
        phase = next
        if next != .launching { disarmLaunchDeadline() }
        if next == .idle {
            // R-31: a dead session's serial must not be preferred at quit or by a later restore.
            serial = nil
            plan = nil
            sessionScreen = nil
            pollErrorShown = false
            actionErrorShown = false
            // The session's restore turned the display back on (journal), whoever turned it off.
            PhoneScreenPower.shared.isOff = false
            displayPoweredOff = false
            desktopReady = false
            desktopIcons.end()
            desktopUnhealthyPolls = 0
            lastDesktopRepair = nil
            adaptiveNoted = false
        }
        onChange?()
    }

    private func desktopOptions(_ plan: DesktopDisplayPlan) -> ScrcpyDesktopOptions {
        ScrcpyDesktopOptions(
            width: plan.width, height: plan.height, dpi: plan.dpi, renderDriver: .metal,
            audioEnabled: settings.audioEnabled, startApp: nil,
            codec: Self.codec, bitRate: Self.bitRate, maxFPS: Self.maxFPS,
            windowFrame: ScrcpyWindowFrame(x: plan.windowX, y: plan.windowY, width: plan.windowWidth, height: plan.windowHeight),
            borderless: plan.borderless, keyboard: .uhid, mouse: .sdk, mouseBind: settings.rightClick.mouseBind, imePolicy: .local,
            moveAppsToPhoneOnClose: settings.moveAppsToPhoneOnClose, systemDecorations: false
        )
    }

    // MARK: Window list

    private func startPolling(serial: String, display: Int) {
        stopPolling()
        let interval: Duration = WirelessScrcpy.isBridgeSerial(serial) ? .milliseconds(1500) : .seconds(1)
        pollTask = Task { [weak self] in
            var failures = 0
            while !Task.isCancelled {
                guard let self else { return }
                do {
                    // Taken before the round trip: the tiler only trusts polls that started after
                    // its resize finished.
                    let startedAt = Date()
                    let all = try await self.tasks.snapshot(serial: serial)
                    failures = 0
                    self.apply(all, display: display, startedAt: startedAt)
                } catch {
                    failures += 1
                    if failures == 3 { self.pollFailed(error) }
                }
                // R-40: back off while the phone does not answer; a cancelled sleep ends the loop.
                let delay = failures == 0 ? self.nextPollDelay(interval) : PollBackoff.delay(after: failures, interval: interval)
                do { try await Task.sleep(for: delay) } catch { return }
            }
        }
    }

    private func stopPolling() {
        pollTask?.cancel()
        pollTask = nil
        burstPolls = 0
    }

    private func nextPollDelay(_ interval: Duration) -> Duration {
        guard burstPolls > 0 else { return interval }
        burstPolls -= 1
        return .milliseconds(250)
    }

    private func apply(_ all: [PhoneTask], display: Int, startedAt: Date) {
        guard phase.display?.displayId == display else { return }
        let next = PcModeTasks.windows(in: all, display: display)
        // R-30: a poll that suddenly lists no windows is not trusted for a desktop repair (which
        // would raise nothing and leave every window behind the desktop).
        let emptiedThisPoll = next.isEmpty && !windows.isEmpty
        var changed = false
        if pollErrorShown {
            pollErrorShown = false
            lastError = nil
            changed = true
        }
        if next != windows {
            windows = next
            changed = true
        }
        for news in oldPhone?.polled(all, display: display) ?? [] {
            switch news {
            case .windows:
                if lastError == Self.fullScreenOnly { lastError = nil }
                changed = true
            case .fullScreenOnly:
                lastError = Self.fullScreenOnly
                changed = true
            case .cameFullScreen:
                onActionError?("This app was already open on the phone, so it fills the screen. Close it and open it again to get a window.")
            }
        }
        if changed { onChange?() }
        onWindowsChanged?(windows, startedAt)
        desktopIcons.windowsAre(windows)
        if !emptiedThisPoll { checkDesktop(all, display: display) }
    }

    /// Keeps Conduit's desktop the display's home task. If it is gone, or came back as a standard
    /// task (which OriginOS draws with a full-width maximized caption bar over the clock), two polls
    /// in a row start a repair: strays closed, the desktop restarted as home, and the windows that
    /// were visible raised above it again. At most one repair every 5 s.
    private func checkDesktop(_ all: [PhoneTask], display: Int) {
        guard desktopReady, desktopRepair == nil, let serial = sessionSerial else { return }
        let desktops = all.filter { $0.component == PcModeTasks.desktopComponent && $0.displayId == display }
        // An unknown type (the dumpsys half of the poll was missing) is not evidence of a problem.
        if desktops.contains(where: { $0.rootActivityType == .home || $0.rootActivityType == nil }) {
            desktopUnhealthyPolls = 0
            return
        }
        desktopUnhealthyPolls += 1
        guard desktopUnhealthyPolls >= 2 else { return }
        if let last = lastDesktopRepair, Date().timeIntervalSince(last) < 5 { return }
        desktopUnhealthyPolls = 0
        lastDesktopRepair = Date()
        let raise = windows.filter(\.isVisible)
        let tasks = self.tasks
        desktopRepair = Task { [weak self] in
            // A failure is retried by a later poll.
            try? await tasks.restoreDesktop(serial: serial, display: display, raising: raise)
            self?.desktopRepair = nil
            self?.refreshSoon()
        }
    }

    private func pollFailed(_ error: Error) {
        guard phase.display != nil else { return }
        pollErrorShown = true
        lastError = "Can't read the PC Mode windows: \(error.localizedDescription)"
        onChange?()
    }

    // MARK: Persistence

    private static func loadSettings() -> PcModeSettings {
        guard let data = UserDefaults.standard.data(forKey: settingsKey),
              let s = try? JSONDecoder().decode(PcModeSettings.self, from: data) else { return PcModeSettings() }
        return s
    }

    private static func saveSettings(_ s: PcModeSettings) {
        if let data = try? JSONEncoder().encode(s) { UserDefaults.standard.set(data, forKey: settingsKey) }
    }
}

/// `screencapture -x -c -o -l <window id>`: one window, no sound, no shadow, written to the
/// clipboard only (`-c`, nothing on disk). Runs through the shared runner with a timeout; the
/// arguments are constants plus a window number.
private enum MacWindowCapture {
    static func copyToPasteboard(windowID: UInt32, timeout: TimeInterval = 5) async -> Bool {
        let out = await ProcessRunner.run("/usr/sbin/screencapture", ["-x", "-c", "-o", "-l", String(windowID)],
                                          options: .init(timeout: timeout))
        return out?.succeeded ?? false
    }
}
