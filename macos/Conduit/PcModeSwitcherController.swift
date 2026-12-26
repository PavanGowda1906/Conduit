import AppKit
import ConduitHelpers

/// The window switcher (⌃⌥⇥ by default): held, it shows the open windows and every further Tab or arrow
/// moves on; letting go brings the chosen one to the front. A quick press goes straight to the last used
/// window. A sideways swipe on the taskbar does the same, held until the fingers leave.
///
/// The keys' release is read from the current modifier state, which needs no permission and no event
/// tap, and works while scrcpy is still the active app.
@MainActor
final class PcModeSwitcherController {
    /// Shorter presses show nothing.
    private static let delay: Duration = .milliseconds(110)
    private static let look: Duration = .milliseconds(20)

    private unowned let taskbar: PcModeTaskbarController
    private let pictures: WindowPictureModel
    /// The Overview or the switcher is about to show windows.
    private let startPictures: () -> Void
    private let model = WindowSwitcherModel()
    private var panel: TaskbarPopoverPanel?
    private var state: WindowSwitch?
    /// The modifiers that hold it; nil while a swipe does.
    private var holding: ShortcutModifiers?
    private var isShown = false
    private var watch: Task<Void, Never>?
    private var monitor: Any?
    /// Cards that appear under a resting pointer are not chosen by it.
    private var pointerAtStart = NSPoint.zero

    init(taskbar: PcModeTaskbarController, pictures: WindowPictureModel, startPictures: @escaping () -> Void) {
        self.taskbar = taskbar
        self.pictures = pictures
        self.startPictures = startPictures
        model.onPick = { [weak self] id in
            self?.state?.select(id)
            self?.end(go: true)
        }
        model.onHover = { [weak self] id in
            guard let self, NSEvent.mouseLocation != self.pointerAtStart else { return }
            self.state?.select(id)
            self.showSelection()
        }
    }

    var isActive: Bool { state != nil }
    /// Also while it fades out.
    var isVisible: Bool { panel?.isVisible ?? false }
    private var isPanelOpen: Bool { panel.map { $0.isVisible && !$0.isDismissing } ?? false }

    /// The next (or previous) window; the first call opens the switcher.
    func step(forward: Bool, holding: ShortcutModifiers?) {
        if state != nil {
            state?.step(forward: forward)
            showSelection()
            return
        }
        guard let start = WindowSwitch(windows: taskbar.model.windows.map(\.window), focused: taskbar.model.focusedTaskId,
                                       forward: forward) else { return }
        taskbar.dismissPopoversKeepingFocus()
        state = start
        self.holding = holding
        pointerAtStart = NSEvent.mouseLocation
        watch = Task { [weak self] in
            let started = ContinuousClock.now
            while true {
                do { try await Task.sleep(for: Self.look) } catch { return }
                guard let self, self.state != nil else { return }
                if let keys = self.holding, !WindowSwitch.isHeld(keys, now: ShortcutModifiers(eventFlags: NSEvent.modifierFlags)) {
                    self.end(go: true)
                } else if self.isShown, !self.isPanelOpen {
                    // Esc, or a click elsewhere.
                    self.end(go: false)
                } else if !self.isShown, ContinuousClock.now - started >= Self.delay {
                    self.show()
                }
            }
        }
    }

    /// The keys or the fingers let go (`go`), or the switch was given up.
    func end(go: Bool) {
        guard let ended = state else { return }
        // A panel that is closing already was closed by the user.
        let picks = go && (!isShown || isPanelOpen)
        let wasShown = isShown
        state = nil
        holding = nil
        isShown = false
        watch?.cancel()
        watch = nil
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
        panel?.dismiss(animated: false)
        if picks, let id = ended.chosen, id != taskbar.model.focusedTaskId,
           let window = taskbar.model.windows.first(where: { $0.id == id })?.window {
            taskbar.focus(window)
        } else if !wasShown {
            // A popover that closed for the switch had the keyboard.
            taskbar.reactivateScrcpy()
        }
    }

    /// Windows changed while it is open.
    func update() {
        guard state != nil else { return }
        state?.update(taskbar.model.windows.map(\.window))
        if state?.chosen == nil { return end(go: false) }
        if isShown { fill() }
    }

    // MARK: Panel

    private func show() {
        guard let area = taskbar.pcModeArea() else { return end(go: false) }
        isShown = true
        startPictures()
        model.set(\.space, CGSize(width: max(area.width - 120, 320), height: max(area.height - 120, 200)))
        fill()
        let panel = self.panel ?? taskbar.makePopover(rootView: WindowSwitcherView(model: model, pictures: pictures), width: 480)
        self.panel = panel
        listen()
        taskbar.presentCentred(panel)
    }

    private func fill() {
        let entries = taskbar.model.windows
        model.set(\.stack, entries.map(\.window))
        model.set(\.entries, (state?.ids ?? []).compactMap { id in entries.first { $0.id == id } })
        showSelection()
    }

    private func showSelection() {
        model.set(\.selected, state?.chosen)
    }

    /// The panel has the keyboard while it is open, so Tab, the arrows and Return arrive here; the shortcut
    /// itself still comes as a hot key.
    private func listen() {
        guard monitor == nil else { return }
        monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            let code = UInt32(event.keyCode)
            let back = event.modifierFlags.contains(.shift)
            let handled = MainActor.assumeIsolated { self?.key(code, shift: back) ?? false }
            return handled ? nil : event
        }
    }

    private func key(_ code: UInt32, shift: Bool) -> Bool {
        guard isShown, isPanelOpen else { return false }
        switch code {
        case KeyCode.tab: step(forward: !shift, holding: nil)
        case KeyCode.returnKey: end(go: true)
        case KeyCode.escape: end(go: false)
        default:
            if let forward = WindowSwitch.step(forKey: code) { step(forward: forward, holding: nil) }
        }
        return true
    }
}
