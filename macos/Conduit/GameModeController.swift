import AppKit
import ConduitHelpers
import ConduitScrcpy

/// Which devices of this Mac the phone's windows pass on: mouse and keyboard in Game Mode, and controllers
/// (`ScrcpyInput`). Conduit's own scrcpy can change its mouse while it runs, if the window has a keyboard of
/// that kind already. Otherwise switching Game Mode opens a running Mirror again at the same place. PC Mode
/// has only the first way: its apps would close.
@MainActor
final class GameModeController: ObservableObject {
    /// Not kept, like on Linux: Conduit always starts with an ordinary pointer.
    @Published private(set) var isOn = false
    /// The Mirror is closing and opening again.
    @Published private(set) var isSwitching = false
    @Published var passesControllers: Bool {
        didSet { UserDefaults.standard.set(passesControllers, forKey: DefaultsKey.mirrorGamepads.rawValue) }
    }

    /// The phone's Android version; nil when it is not known.
    var phoneSdk: () -> Int? = { nil }
    /// The Mirror has switched the phone's panel off.
    var isPanelDark: () -> Bool = { false }
    /// The Mirror is being recorded, or about to be.
    var isRecording: () -> Bool = { false }
    var announce: (_ title: String, _ detail: String) -> Void = { _, _ in }

    private let scrcpy: ScrcpySessionManager
    /// What a running window was asked for last, until its client answers.
    private var asked: [ScrcpySessionKey: (on: Bool, pid: Int32)] = [:]
    /// Phones that did not allow such devices, until Conduit quits.
    private var refusedBy: Set<String> = []

    init(scrcpy: ScrcpySessionManager) {
        self.scrcpy = scrcpy
        passesControllers = UserDefaults.standard.object(forKey: DefaultsKey.mirrorGamepads.rawValue) as? Bool ?? true
        scrcpy.inputFor = { [weak self] mode in
            guard let self else { return ScrcpyInput() }
            return ScrcpyInput.wanted(for: mode, gameMode: self.isOn, gamepads: self.passesControllers,
                                      phoneSdk: self.phoneSdk(), phoneRefuses: self.phoneRefuses)
        }
        // At every start, not only when it is switched on: the pointer is gone as soon as the window is there.
        scrcpy.onStarted = { [weak self] key, input in
            if key == .screen, input.gameMode { self?.announce("Game Mode is on", Self.howToLeave) }
        }
        scrcpy.onDevicesRefused = { [weak self] key, input in self?.refused(key, input) }
        scrcpy.onGameMode = { [weak self] key, on in self?.answered(key, on) }
    }

    private var phoneRefuses: Bool { SessionSecretStore.roster.inUse.map { refusedBy.contains($0.peerId) } ?? false }

    func toggle() { set(!isOn) }

    func set(_ on: Bool) {
        guard on != isOn, !isSwitching else { return }
        if isRecording(), !scrcpy.canSwitchGameMode(.screen) {
            return announce(on ? "Game Mode is unavailable" : "Game Mode stays on", GameModeChange.Reason.recording.message)
        }
        if on, phoneRefuses { return announce("Game Mode is unavailable", Self.refusal) }
        guard let running = scrcpy.requested(for: .screen) else {
            // Just starting: what it passes on is decided.
            if scrcpy.isRunning(.screen) { return }
            // Nothing is open: it counts from the next start.
            if on, let why = problem(with: scrcpy.screenOptions) { return announce("Game Mode is unavailable", why) }
            isOn = on
            return
        }
        switch GameModeChange.whileRunning(running.mode, turningOn: on, phoneSdk: phoneSdk(),
                                            canSwitch: scrcpy.canSwitchGameMode(.screen)) {
        case .refused(let why):
            announce(on ? "Game Mode is unavailable" : "Game Mode stays on", why.message)
        case .live:
            isOn = on
            ask(on, .screen)
        case .nextStart:
            isOn = on
            announce(on ? "Game Mode starts with the next Mirror" : "Game Mode ends with this Mirror",
                     "Flex Display closes its apps when it starts again. Stop and start the Mirror when you are ready.")
        case .restart:
            isOn = on
            isSwitching = true
            Task {
                let open = await reopen()
                isSwitching = false
                if open, !on { announce("Game Mode is off", "") }
            }
        }
    }

    // MARK: PC Mode

    /// Only for this session: PC Mode starts with an ordinary pointer.
    var isOnInPcMode: Bool { scrcpy.isInGameMode(.desktop) }

    /// Nil: PC Mode is not there yet.
    private func pcModeChange(turningOn: Bool) -> GameModeChange? {
        scrcpy.requested(for: .desktop).map {
            GameModeChange.whileRunning($0.mode, turningOn: turningOn, phoneSdk: phoneSdk(), canSwitch: scrcpy.canSwitchGameMode(.desktop))
        }
    }

    /// Why it can't be switched on in PC Mode.
    var pcModeProblem: String? {
        if case .refused(let why)? = pcModeChange(turningOn: true) { return why.message }
        return nil
    }

    func togglePcMode() {
        let on = !(pending(.desktop) ?? isOnInPcMode)
        switch pcModeChange(turningOn: on) {
        case .live?: ask(on, .desktop)
        case .refused(let why)?: announce("Game Mode is unavailable", why.message)
        default: break
        }
    }

    // MARK: A window that stays open

    private func ask(_ on: Bool, _ key: ScrcpySessionKey) {
        guard let pid = scrcpy.pid(for: key), scrcpy.setGameMode(on, for: key) else { return }
        asked[key] = (on, pid)
    }

    private func pending(_ key: ScrcpySessionKey) -> Bool? {
        asked[key].flatMap { $0.pid == scrcpy.pid(for: key) ? $0.on : nil }
    }

    private func answered(_ key: ScrcpySessionKey, _ on: Bool) {
        guard let wanted = pending(key), wanted != on else {
            asked[key] = nil
            return announce(on ? "Game Mode is on" : "Game Mode is off", on ? Self.howToLeave : "")
        }
        // The answer to a press before the last one, or it could not. Then what the window has is what counts.
        Task {
            try? await Task.sleep(for: .milliseconds(500))
            guard let wanted = pending(key), wanted != scrcpy.isInGameMode(key) else { return }
            asked[key] = nil
            if key == .screen { isOn = scrcpy.isInGameMode(key) }
            announce(wanted ? "Game Mode is unavailable" : "Game Mode stays on", "Close the window and open it again, then try once more.")
        }
    }

    /// Why a Mirror with these options would open without it.
    func problem(with options: ScrcpyScreenOptions) -> String? {
        if case .refused(let why) = GameModeChange.whileRunning(.screen(options), turningOn: true, phoneSdk: phoneSdk()) { return why.message }
        return nil
    }

    static let howToLeave = "Press the left ⌘ key to free the pointer. Click the picture to go on."
    private static let refusal = "Your phone doesn't let a computer add a mouse, keyboard or controller."

    /// Closes the Mirror and opens it again where it was. `change`: what is different then.
    func reopen(_ change: (inout ScrcpyConfig) -> Void = { _ in }) async -> Bool {
        var place: ScrcpyWindowPlace?
        if let pid = scrcpy.pid(for: .screen), let window = await ScrcpyWindowLocator.locate(pid: pid) {
            place = Self.place(of: window.bounds, borderless: Self.isBorderless(scrcpy.requested(for: .screen)))
        }
        let dark = isPanelDark()
        return await scrcpy.restart(.screen) { config in
            config.place = place
            // As the phone is now, not as it was when the Mirror started.
            if case .screen(var o) = config.mode {
                o.screenOff = dark
                config.mode = .screen(o)
            }
            change(&config)
        }
    }

    /// The same for a change that comes by itself: Game Mode waits for it.
    func reopenAsSwitch(_ change: (inout ScrcpyConfig) -> Void) async -> Bool {
        guard !isSwitching else { return false }
        isSwitching = true
        defer { isSwitching = false }
        return await reopen(change)
    }

    private static func isBorderless(_ config: ScrcpyConfig?) -> Bool {
        if case .screen(let o) = config?.mode { return o.borderless }
        return false
    }

    /// `bounds` from the window list, which counts from the top-left corner of the first screen like scrcpy.
    private static func place(of bounds: CGRect, borderless: Bool) -> ScrcpyWindowPlace? {
        guard let first = NSScreen.screens.first else { return nil }
        let screens = NSScreen.screens.map {
            CGRect(x: $0.frame.minX, y: first.frame.maxY - $0.frame.maxY, width: $0.frame.width, height: $0.frame.height)
        }
        let titled: NSWindow.StyleMask = [.titled, .closable, .miniaturizable, .resizable]
        let titleBar = borderless ? 0 : NSWindow.frameRect(forContentRect: .zero, styleMask: titled).height
        return ScrcpyWindowPlace(bounds: bounds, screens: screens, titleBar: titleBar)
    }

    private func refused(_ key: ScrcpySessionKey, _ input: ScrcpyInput) {
        if let phone = SessionSecretStore.roster.inUse?.peerId { refusedBy.insert(phone) }
        if input.gameMode { isOn = false }
        announce(input.gameMode ? "Game Mode is unavailable" : "Controllers are unavailable", Self.refusal)
    }
}
