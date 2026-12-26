import AppKit
import ConduitHelpers

/// The parts of PC Mode around the taskbar that have no button of their own there: window switcher, window
/// pictures, calendar, list of shortcuts, level bars, and swipes on the taskbar. Owned by
/// `PcModeTaskbarController`; its popovers are registered there, so they count as PC Mode context.
@MainActor
final class PcModeExtras {
    /// For the Overview's and the switcher's cards.
    let pictures = WindowPictureModel()

    private unowned let taskbar: PcModeTaskbarController
    private let environment: AppEnvironment
    private let shortcuts: ShortcutStore
    private let levels: PcModeLevelController
    private lazy var switcher = PcModeSwitcherController(taskbar: taskbar, pictures: pictures) { [weak self] in
        self?.startPictures()
    }
    private let calendarModel = CalendarPopoverModel()
    private var calendarPanel: TaskbarPopoverPanel?
    private var listPanel: TaskbarPopoverPanel?
    /// The shortcut whose keys are down, going on until they are released.
    private var repeating: (action: ShortcutAction, task: Task<Void, Never>)?
    private var swipe = TrackpadSwipe()

    init(taskbar: PcModeTaskbarController, tray: PcModeTrayController, environment: AppEnvironment,
         shortcuts: ShortcutStore = .shared) {
        self.taskbar = taskbar
        self.environment = environment
        self.shortcuts = shortcuts
        levels = PcModeLevelController(taskbar: taskbar, tray: tray, pcMode: environment.pcMode)
        taskbar.shortcutList.onChange = { [weak taskbar] in
            taskbar?.dismissPopoversKeepingFocus()
            taskbar?.onOpenSettings?()
        }
    }

    /// After every taskbar refresh.
    func update() {
        switcher.update()
        if !taskbar.presenting, !taskbar.isOverviewVisible, !switcher.isVisible { pictures.stop() }
        taskbar.model.tray.set(\.isCalendarOpen, calendarPanel.map { $0.isVisible && !$0.isDismissing } ?? false)
    }

    /// PC Mode ended: no picture and no level is kept.
    func endSession() {
        stopRepeating()
        switcher.end(go: false)
        swipe = TrackpadSwipe()
        levels.endSession()
        pictures.stop()
        taskbar.model.tray.set(\.isCalendarOpen, false)
    }

    // MARK: Shortcuts

    /// `true` when the shortcut was handled here.
    func perform(_ action: ShortcutAction) -> Bool {
        stopRepeating()
        // While windows are being switched, the keys held for that make other shortcuts out of the arrows.
        if switcher.isActive, action != .pcSwitchWindows {
            if let forward = shortcuts.combo(for: action).flatMap({ WindowSwitch.step(forKey: $0.keyCode) }) {
                switcher.step(forward: forward, holding: nil)
            }
            return true
        }
        guard run(action) else { return false }
        startRepeating(action)
        return true
    }

    private func run(_ action: ShortcutAction) -> Bool {
        switch action {
        case .pcSwitchWindows: switcher.step(forward: true, holding: shortcuts.combo(for: action)?.modifiers ?? [])
        case .pcShortcutList: toggleShortcutList()
        case .pcVolumeUp: levels.press(.volume, .by(up: true))
        case .pcVolumeDown: levels.press(.volume, .by(up: false))
        case .pcMute: levels.press(.volume, .mute)
        case .pcBrightnessUp: levels.press(.brightness, .by(up: true))
        case .pcBrightnessDown: levels.press(.brightness, .by(up: false))
        default: return false
        }
        return true
    }

    func released(_ action: ShortcutAction) {
        if repeating?.action == action { stopRepeating() }
    }

    /// Hot keys do not repeat by themselves. The modifiers are looked at too, in case the release is missed.
    private func startRepeating(_ action: ShortcutAction) {
        guard let interval = action.repeatInterval, let keys = shortcuts.combo(for: action)?.modifiers else { return }
        let task = Task { [weak self] in
            var wait = NSEvent.keyRepeatDelay
            while true {
                do { try await Task.sleep(for: .seconds(wait)) } catch { return }
                guard let self, self.taskbar.contextActive,
                      WindowSwitch.isHeld(keys, now: ShortcutModifiers(eventFlags: NSEvent.modifierFlags)) else { return }
                // The switcher may have ended meanwhile (Esc, a click); holding on must not open it again.
                if action == .pcSwitchWindows, !self.switcher.isActive { return }
                _ = self.run(action)
                wait = interval
            }
        }
        repeating = (action, task)
    }

    private func stopRepeating() {
        repeating?.task.cancel()
        repeating = nil
    }

    // MARK: Pictures

    /// Before the Overview or the switcher opens. Does nothing unless Screen Recording is allowed.
    func startPictures() {
        pictures.start(pid: environment.scrcpy.pid(for: .desktop), display: environment.pcMode.display,
                       borderless: environment.pcMode.plan?.borderless ?? false)
    }

    /// Room for the Overview's cards.
    var overviewSpace: CGSize {
        let area = taskbar.pcModeArea() ?? CGRect(x: 0, y: 0, width: 960, height: 600)
        return CGSize(width: min(max(area.width - 80, 320), 860), height: min(max(area.height - 180, 200), 480))
    }

    // MARK: Calendar and list of shortcuts

    func toggleCalendar() {
        let panel = calendarPanel ?? taskbar.makePopover(rootView: CalendarPopoverView(model: calendarModel),
                                                         width: CalendarPopoverView.width)
        calendarPanel = panel
        if !panel.isVisible { calendarModel.month = Date() }
        taskbar.toggle(panel, anchor: .clock)
    }

    func toggleShortcutList() {
        let panel = listPanel ?? taskbar.makePopover(rootView: ShortcutListView(model: taskbar.shortcutList), width: ShortcutListView.width)
        listPanel = panel
        if panel.isVisible && !panel.isDismissing { return panel.dismiss() }
        taskbar.shortcutList.fit(max((taskbar.pcModeArea()?.height ?? 600) - 180, 160))
        taskbar.presentCentred(panel)
    }

    // MARK: Swipes on the taskbar

    /// Two fingers on a trackpad (or one on a Magic Mouse) over the taskbar. A mouse wheel has no phases and
    /// does nothing here.
    func scrolled(_ event: NSEvent) {
        guard event.hasPreciseScrollingDeltas, event.momentumPhase.isEmpty else { return }
        let phase = event.phase
        if phase.contains(.began) {
            // The end of the last one got lost.
            act(swipe.end(cancelled: true))
            swipe.begin()
        }
        if phase.contains(.began) || phase.contains(.changed) {
            let (dx, dy) = TrackpadSwipe.fingers(dx: event.scrollingDeltaX, dy: event.scrollingDeltaY,
                                                 natural: event.isDirectionInvertedFromDevice)
            act(swipe.update(dx: dx, dy: dy))
        }
        if phase.contains(.ended) || phase.contains(.cancelled) {
            act(swipe.end(cancelled: phase.contains(.cancelled)))
        }
    }

    private func act(_ step: TrackpadSwipe.Step?) {
        switch step {
        case .go(let direction):
            switch TaskbarSwipe(direction) {
            case .overview:
                if !taskbar.model.isOverviewOpen { taskbar.toggleOverview() }
            case .desktop:
                // Down first closes what is open.
                if taskbar.isPopoverOpen { taskbar.dismissPopovers(animated: true) } else { taskbar.showDesktop() }
            case .switchWindows(let forward):
                switcher.step(forward: forward, holding: nil)
            }
        case .end(let done):
            switcher.end(go: done)
        case nil:
            break
        }
    }
}
