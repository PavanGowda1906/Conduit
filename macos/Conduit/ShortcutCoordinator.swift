import AppKit
import Combine
import ConduitHelpers
import ConduitScrcpy

/// Runs every keyboard shortcut from `ShortcutStore`:
/// - App Navigation and Actions & Toggles are menu key equivalents, kept in step with the store on
///   every change (`bind(_:to:)`), and performed here.
/// - Mirror Mode and PC Mode are Carbon hot keys (`HotkeyCenter`). The active set follows the
///   frontmost app: PC Mode while its scrcpy window, taskbar or popovers are frontmost, Mirror Mode
///   while the Mirror scrcpy window is, none otherwise.
/// - Hot keys pause while the Settings editor records a shortcut.
@MainActor
final class ShortcutCoordinator {
    let store: ShortcutStore
    private let hotkeys: HotkeyCenter
    private let environment: AppEnvironment
    /// Lazy: the Workspace window is only created the first time it is needed.
    private let workspaceProvider: () -> WorkspaceWindowController
    private var workspace: WorkspaceWindowController { workspaceProvider() }
    private let settingsProvider: () -> SettingsWindowController
    private let taskbar: PcModeTaskbarController
    private let phone: PhoneQuickActions
    private var menuBindings: [(action: ShortcutAction, item: NSMenuItem)] = []
    private var cancellables: Set<AnyCancellable> = []
    private var workspaceObserver: NSObjectProtocol?

    init(environment: AppEnvironment, workspace: @escaping () -> WorkspaceWindowController,
         settings: @escaping () -> SettingsWindowController,
         taskbar: PcModeTaskbarController, phone: PhoneQuickActions, store: ShortcutStore = .shared) {
        self.environment = environment
        self.workspaceProvider = workspace
        self.settingsProvider = settings
        self.taskbar = taskbar
        self.phone = phone
        self.store = store
        hotkeys = HotkeyCenter(store: store)
        hotkeys.onAction = { [weak self] action in self?.perform(action) }
        hotkeys.onRelease = { [weak self] action in self?.taskbar.shortcutReleased(action) }
        hotkeys.onFailuresChange = { [weak self] in self?.updateNotes() }
        store.didChange.sink { [weak self] in self?.bindingsChanged() }.store(in: &cancellables)
        environment.commands.$isRecordingShortcut
            .removeDuplicates()
            .sink { [weak self] recording in self?.hotkeys.setPaused(recording) }
            .store(in: &cancellables)
        taskbar.onContextChange = { [weak self] _ in self?.updateScope() }
        workspaceObserver = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.didActivateApplicationNotification, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.updateScope() }
        }
        updateNotes()
        updateScope()
    }

    /// App termination.
    func tearDown() {
        hotkeys.tearDown()
        cancellables.removeAll()
        if let workspaceObserver { NSWorkspace.shared.notificationCenter.removeObserver(workspaceObserver) }
        workspaceObserver = nil
    }

    // MARK: Context

    /// Re-picks the hot key scope. Called on app activation, PC Mode context changes and scrcpy
    /// session changes.
    func updateScope() {
        hotkeys.setActiveScope(resolveScope())
    }

    private func resolveScope() -> ShortcutScope? {
        if taskbar.contextActive { return .pcMode }
        if let pid = environment.scrcpy.pid(for: .screen),
           NSWorkspace.shared.frontmostApplication?.processIdentifier == pid {
            return .mirrorMode
        }
        return nil
    }

    // MARK: Menu key equivalents

    /// Keeps `item`'s key equivalent equal to `action`'s binding (none when unassigned).
    func bind(_ item: NSMenuItem, to action: ShortcutAction) {
        menuBindings.append((action, item))
        applyKeyEquivalent(to: item, for: action)
    }

    private func applyKeyEquivalent(to item: NSMenuItem, for action: ShortcutAction) {
        if let combo = store.combo(for: action), let key = combo.menuKeyEquivalent {
            item.keyEquivalent = key
            item.keyEquivalentModifierMask = combo.modifiers.eventFlags
        } else {
            item.keyEquivalent = ""
            item.keyEquivalentModifierMask = []
        }
    }

    private func bindingsChanged() {
        for (action, item) in menuBindings { applyKeyEquivalent(to: item, for: action) }
        updateNotes()
    }

    /// Refused Mirror / PC Mode combos for the editor and the PC Mode taskbar. A refusal stops
    /// counting once the action is bound to something else.
    private func updateNotes() {
        var unavailable: Set<ShortcutAction> = []
        for list in hotkeys.failures.values {
            for (action, combo) in list where store.combo(for: action) == combo { unavailable.insert(action) }
        }
        if environment.commands.unavailableHotkeys != unavailable {
            environment.commands.unavailableHotkeys = unavailable
        }
        let pcFailed = ShortcutAction.actions(in: .pcMode).filter { unavailable.contains($0) }
        taskbar.updateShortcutNotes(failed: pcFailed, store: store)
    }

    // MARK: Performing

    func perform(_ action: ShortcutAction) {
        switch action.scope {
        case .pcMode: taskbar.performShortcut(action)
        case .mirrorMode: performMirror(action)
        case .appNavigation, .appActions: performApp(action)
        }
    }

    /// Menu validation: a disabled item's key equivalent does not fire.
    func canPerform(_ action: ShortcutAction) -> Bool {
        let env = environment
        switch action {
        case .toggleMirror: return env.isMirroring || Self.routeUsable(env.streamRoute)
        case .showPhones: return env.pairing.isPaired
        case .toggleCamera: return env.isCameraRunning || Self.routeUsable(env.streamRoute)
        case .toggleCameraRecording: return env.cameraRecording.canToggle
        case .toggleScreenRecording: return env.screenRecording.canToggle
        case .togglePcMode: return env.pcMode.isActive || env.streamRoute.isScrcpy
        case .toggleMount: return !env.mounts.isBusy && (env.mounts.mountedURL != nil || env.tunnel.state == .active)
        case .takeScreenshot, .togglePhoneScreenOff, .toggleWifi, .toggleMobileData, .toggleBluetooth,
             .toggleDoNotDisturb, .cycleRinger, .toggleLocation:
            return env.adbReachable
        default: return true
        }
    }

    private static func routeUsable(_ route: PhoneStreamRoute) -> Bool {
        if case .unavailable = route { return false }
        return true
    }

    private func performApp(_ action: ShortcutAction) {
        let env = environment
        if let section = WorkspaceSection(shortcut: action) {
            workspace.show()
            env.commands.show(section)
            return
        }
        switch action {
        case .openSettings:
            settingsProvider().show()
        case .focusSearch:
            focusSearch()
        case .openCommands:
            workspace.show()
            env.commands.isSearchOpen.toggle()
        case .showPhones:
            workspace.show()
            env.commands.sheet = env.commands.sheet == .phones ? nil : .phones
        case .toggleWorkspace:
            if let window = workspace.window, window.isVisible, window.isKeyWindow, NSApp.isActive {
                window.performClose(nil)
            } else {
                workspace.show()
            }
        case .refreshView:
            refreshCurrentView()
        case .toggleMirror:
            env.toggleMirror(ScrcpyConfig(mode: .screen(env.scrcpy.screenOptions), windowTitle: "Conduit — Phone"))
        case .toggleCamera:
            env.toggleCamera()
        case .toggleCameraRecording:
            env.cameraRecording.toggle()
        case .toggleScreenRecording:
            env.screenRecording.toggle()
        case .togglePcMode:
            env.pcMode.toggle()
        case .toggleClipboardSync:
            env.clipboard.autoSyncEnabled.toggle()
            let on = env.clipboard.autoSyncEnabled
            phone.toast.show(icon: "content_paste", title: "Shared clipboard \(on ? "on" : "off")")
        case .toggleMount:
            if env.mounts.mountedURL != nil { env.mounts.unmount() } else { env.mounts.mount() }
        case .takeScreenshot:
            phone.copyScreenshot(display: nil)
        case .togglePhoneScreenOff:
            toggleScreenOff()
        case .toggleWifi: phone.toggleSystem(.wifi)
        case .toggleMobileData: phone.toggleSystem(.mobileData)
        case .toggleBluetooth: phone.toggleSystem(.bluetooth)
        case .toggleDoNotDisturb: phone.toggleSystem(.doNotDisturb)
        case .toggleLocation: phone.toggleSystem(.location)
        case .cycleRinger: phone.cycleRinger()
        default:
            break
        }
    }

    /// The front window's search field takes the focus; a section without one beeps.
    private func focusSearch() {
        let commands = environment.commands
        let target = commands.target
        if target == .settings { settingsProvider().show() } else { workspace.show() }
        guard target.hasSearch else {
            NSSound.beep()
            return
        }
        // After the window is key, so the field can take focus.
        DispatchQueue.main.async {
            // Kept as pending too: a window that is still building its view takes it on appear (A2).
            MainActor.assumeIsolated { commands.requestFocusSearch(in: target == .settings ? .settings : .workspace) }
        }
    }

    private func refreshCurrentView() {
        let env = environment
        let connected = env.tunnel.state == .active
        switch env.commands.target {
        case .section(.home) where connected: env.telemetry.refreshWithArtwork()
        case .section(.files): env.fileBrowser.refresh()
        case .section(.apps) where connected && !env.appCatalog.isLoading: env.appCatalog.refresh(device: env.tunnel.deviceModel)
        case .settings where connected: env.notifications.refreshPermissions()
        default: NSSound.beep()
        }
    }

    /// PC Mode owns the phone screen's power while it runs (Quick Settings shows the same state).
    private func toggleScreenOff() {
        let pcMode = environment.pcMode
        if pcMode.isActive {
            let on = !pcMode.isScreenOff
            pcMode.setScreenOff(on) { [weak self] error in
                if let error {
                    self?.phone.toast.show(icon: "error", title: "Screen did not change", detail: error)
                } else {
                    self?.phone.toast.show(icon: on ? "mobile_off" : "smartphone", title: on ? "Phone screen off" : "Phone screen on")
                }
            }
        } else {
            phone.toggleScreenOff(mirroring: environment.scrcpy.isRunning(.screen))
        }
    }

    private func performMirror(_ action: ShortcutAction) {
        let scrcpy = environment.scrcpy
        guard scrcpy.isRunning(.screen) else { return }
        // A Flex Display mirror runs on its own virtual display.
        let display = scrcpy.virtualDisplay(for: .screen)?.displayId
        switch action {
        case .mirrorBack: phone.sendKey(.back, display: display ?? 0)
        case .mirrorHome: phone.sendKey(.home, display: display ?? 0)
        case .mirrorRecents: phone.sendKey(.appSwitch, display: display ?? 0)
        case .mirrorVolumeUp: phone.sendKey(.volumeUp, display: 0)
        case .mirrorVolumeDown: phone.sendKey(.volumeDown, display: 0)
        case .mirrorScreenOff: toggleScreenOff()
        case .mirrorScreenshot: phone.copyScreenshot(display: display)
        case .mirrorRotate:
            if !scrcpy.rotateDisplay(.screen, clockwise: 1) {
                phone.toast.show(icon: "screen_rotation", title: "Rotate is unavailable",
                                 detail: "It needs the scrcpy build bundled with Conduit (scripts/build-scrcpy.sh).")
            }
        case .mirrorGameMode: environment.gameMode.toggle()
        case .mirrorStop: scrcpy.stop(.screen)
        default: break
        }
    }
}

extension ShortcutModifiers {
    /// The same modifiers as AppKit event flags (menu key equivalents, recorded events).
    var eventFlags: NSEvent.ModifierFlags {
        var flags: NSEvent.ModifierFlags = []
        if contains(.command) { flags.insert(.command) }
        if contains(.shift) { flags.insert(.shift) }
        if contains(.option) { flags.insert(.option) }
        if contains(.control) { flags.insert(.control) }
        return flags
    }

    init(eventFlags: NSEvent.ModifierFlags) {
        var m: ShortcutModifiers = []
        if eventFlags.contains(.command) { m.insert(.command) }
        if eventFlags.contains(.shift) { m.insert(.shift) }
        if eventFlags.contains(.option) { m.insert(.option) }
        if eventFlags.contains(.control) { m.insert(.control) }
        self = m
    }
}
