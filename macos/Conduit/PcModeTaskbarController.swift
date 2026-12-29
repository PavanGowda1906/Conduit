import AppKit
import ConduitHelpers
import SwiftUI

/// One taskbar app button as the view shows it.
struct TaskbarAppEntry: Identifiable, Equatable {
    let item: TaskbarItem
    let label: String
    let icon: NSImage?
    /// The app's top window fills the display.
    var isMaximized = false

    var id: String { item.package }

    static func == (a: TaskbarAppEntry, b: TaskbarAppEntry) -> Bool {
        a.item == b.item && a.label == b.label && a.icon === b.icon && a.isMaximized == b.isMaximized
    }
}

/// One row of the Overview popover.
struct TaskbarWindowEntry: Identifiable, Equatable {
    let window: PhoneTask
    let label: String
    let icon: NSImage?
    let isFocused: Bool
    var isMaximized = false

    var id: Int { window.taskId }
    /// Hidden behind the desktop (minimized, or Home).
    var isMinimized: Bool { !window.isVisible }
    /// Its state and size.
    var subtitle: String {
        let size = "\(window.bounds.width) × \(window.bounds.height)"
        if isMinimized { return "Minimized · \(size)" }
        if isMaximized { return isFocused ? "In front · Maximized" : "Maximized" }
        return isFocused ? "In front · \(size)" : size
    }

    static func == (a: TaskbarWindowEntry, b: TaskbarWindowEntry) -> Bool {
        a.window == b.window && a.label == b.label && a.icon === b.icon && a.isFocused == b.isFocused
            && a.isMaximized == b.isMaximized
    }
}

/// Taskbar controls that popovers anchor to, plus the outer zones (measured for overflow fitting).
enum TaskbarAnchor: Hashable {
    case drawer
    case overview
    case leftZone
    case rightZone
    /// The tray's bell (notifications popover).
    case notifications
    /// The tray's Quick Settings button.
    case quickSettings
    /// The tray's clock (calendar).
    case clock
}

/// What the taskbar's buttons do. Implemented by `PcModeTaskbarController`.
@MainActor
protocol TaskbarActions: AnyObject {
    func toggleDrawer()
    func toggleOverview()
    func toggleGameMode()
    func showDesktop()
    func goBack()
    /// A click on the app's button: what `TaskbarItem.click` says.
    func click(_ item: TaskbarItem)
    /// Focuses the app's top window (restoring it when minimized), or opens an app that is not running.
    func activate(_ item: TaskbarItem)
    func closeTopWindow(of item: TaskbarItem)
    func focusWindow(_ window: PhoneTask)
    func closeWindow(_ window: PhoneTask)
    func snap(_ side: TileSnap, item: TaskbarItem)
    func monocle(_ item: TaskbarItem)
    /// Minimize hides the app's top window behind the desktop; Restore brings it back.
    func toggleMinimize(_ item: TaskbarItem)
    /// Maximize fills the display with the app's top window; Restore Size puts it back.
    func toggleMaximize(_ item: TaskbarItem)
    func toggleMinimizeWindow(_ window: PhoneTask)
    func toggleMaximizeWindow(_ window: PhoneTask)
    func snapWindow(_ side: TileSnap, window: PhoneTask)
    func togglePin(_ package: String)
    func toggleDesktopIcon(_ package: String)
    /// The active layout again switches to Floating.
    func selectLayout(_ layout: TileLayout)
    func toggleNotifications()
    func toggleQuickSettings()
    func toggleCalendar()
    func showShortcutList()
}

/// State the PC Mode taskbar and its popovers render. Values are only assigned when they change,
/// so unrelated store updates never re-render the bar.
@MainActor
final class TaskbarModel: ObservableObject {
    @Published var items: [TaskbarAppEntry] = []
    @Published var windows: [TaskbarWindowEntry] = []
    @Published var focusedTaskId: Int?
    /// `nil` is Floating.
    @Published var layout: TileLayout?
    @Published var autoTile = true
    @Published var pinnedFull = false
    /// Apps with an icon on the desktop; nil where there are no icons.
    @Published var onDesktop: Set<String>?
    @Published var isDrawerOpen = false
    @Published var isOverviewOpen = false
    /// App Drawer button tooltip; names PC Mode shortcuts macOS refused to register.
    @Published var drawerHelp = "All apps"
    /// The system tray (right zone) is its own model (R-44): a ping, battery or unread-count change
    /// re-renders only the tray zone, never the app buttons.
    let tray = TaskbarTrayModel()

    weak var actions: TaskbarActions? {
        didSet { tray.actions = actions }
    }
    /// Control frames in the taskbar's coordinate space (top-left origin). Not published: the view
    /// writes it while laying out.
    var anchors: [TaskbarAnchor: CGRect] = [:]

    func set<Value: Equatable>(_ keyPath: ReferenceWritableKeyPath<TaskbarModel, Value>, _ value: Value) {
        if self[keyPath: keyPath] != value { self[keyPath: keyPath] = value }
    }
}

/// The PC Mode taskbar's system tray: bell, route and battery pill, Quick Settings button. Fed by
/// `PcModeTrayController`, which subscribes to the latency, battery and notification sources
/// itself (R-44) instead of waiting for the app-wide store change.
@MainActor
final class TaskbarTrayModel: ObservableObject {
    /// Active, non-ongoing notifications not seen in the popover yet (memory only).
    @Published var unreadCount = 0
    /// Material Symbols name of the tunnel route; nil while not connected.
    @Published var routeIcon: String?
    /// `Cable`; nil while not connected.
    @Published var routeText: String?
    @Published var routeHelp: String?
    @Published var batteryPercent: Int?
    @Published var batteryCharging = false
    @Published var isNotificationsOpen = false
    @Published var isQuickSettingsOpen = false
    @Published var isCalendarOpen = false
    /// Whether Game Mode is on; nil: it is not offered, as no game is in front.
    @Published var gameMode: Bool?

    weak var actions: TaskbarActions?

    func set<Value: Equatable>(_ keyPath: ReferenceWritableKeyPath<TaskbarTrayModel, Value>, _ value: Value) {
        if self[keyPath: keyPath] != value { self[keyPath: keyPath] = value }
    }
}

/// Runs the PC Mode taskbar: a 48 pt non-activating panel docked in the strip the planner keeps
/// free (full-screen style) or right under the scrcpy window (windowed style), shown only while PC
/// Mode runs and its context is active, plus the Overview popover, the App Drawer, the system tray
/// (`PcModeTrayController`: notifications and Quick Settings). PC Mode keyboard shortcuts arrive
/// through `performShortcut` (`ShortcutCoordinator` registers them only while the context is
/// active). Window actions go through `PcModeController` and tiling through
/// `PcModeTilingController`, never blocking the main actor.
@MainActor
final class PcModeTaskbarController: TaskbarActions, AppDrawerActions {
    let model = TaskbarModel()
    let drawerModel = AppDrawerModel()
    let tiling: PcModeTilingController
    /// Quick Settings' Settings button: opens the Conduit Workspace (set by AppDelegate).
    var onOpenSettings: (() -> Void)?

    /// PC Mode is running and the user is working in it: the scrcpy window is frontmost, or a
    /// Conduit PC Mode panel is visible or key. The taskbar shows only then; shortcuts use it too.
    private(set) var contextActive = false
    var onContextChange: ((Bool) -> Void)?

    private(set) var pinned: PinnedApps
    private var recent: RecentApps
    private let environment: AppEnvironment
    /// The right zone: notifications popover, route and battery, Quick Settings.
    private lazy var tray = PcModeTrayController(taskbar: self, environment: environment, tiling: tiling)
    /// Window switcher and pictures, calendar, list of shortcuts, level bars, swipes.
    private lazy var extras = PcModeExtras(taskbar: self, tray: tray, environment: environment)
    private var pcMode: PcModeController { environment.pcMode }
    private var scrcpy: ScrcpySessionManager { environment.scrcpy }
    private var appCatalog: AppCatalogStore { environment.appCatalog }

    private var taskbarPanel: TaskbarPanel?
    private var overviewPanel: TaskbarPopoverPanel?
    private var drawerPanel: TaskbarPopoverPanel?
    /// Failed taskbar and window actions (memory only).
    private let toastModel = TaskbarToastModel()
    let shortcutList = ShortcutListModel()
    private var toastPanel: TaskbarToastPanel?
    private static let toastDuration: TimeInterval = 4.5
    /// The catalog the drawer's tiles were built from (rebuilt only when it changes).
    private var drawerSourceApps: [AppInfo]?
    private var drawerSourceIconCount = 0
    private var popovers: [TaskbarPopoverPanel] = []
    /// A popover is replacing another; its dismissal must not hand focus back to scrcpy.
    private(set) var presenting = false
    private var observers: [NSObjectProtocol] = []
    private var workspaceObservers: [NSObjectProtocol] = []
    private var sessionActive = false
    private var isTornDown = false
    /// A focus clicked in the taskbar, shown before the phone reports it.
    private var optimisticFocus: (taskId: Int, until: Date)?
    private static let optimisticFocusLifetime: TimeInterval = 2
    /// scrcpy's window in AppKit coordinates (windowed style).
    private var scrcpyWindowFrame: CGRect?
    private var locating = false

    init(environment: AppEnvironment, tiling: PcModeTilingController) {
        self.environment = environment
        self.tiling = tiling
        pinned = PinnedApps.decode(UserDefaults.standard.data(forKey: PinnedApps.defaultsKey))
        recent = RecentApps(UserDefaults.standard.stringArray(forKey: DefaultsKey.pcModeRecentPackages.rawValue) ?? [])
        model.actions = self
        drawerModel.actions = self
        tiling.onChange = { [weak self] in self?.refresh() }
        environment.pcMode.onActionError = { [weak self] message in self?.showToast(message) }
        observeContext()
    }

    // MARK: Toast

    /// Shows `message` above the taskbar for a few seconds (a newer message replaces it). Never
    /// takes focus from scrcpy.
    func showToast(_ message: String) {
        guard sessionActive, !isTornDown, let strip = taskbarPanel?.frame ?? targetFrame() else { return }
        toastModel.set(message)
        let panel = toastPanel ?? TaskbarToastPanel(rootView: TaskbarToastView(model: toastModel))
        toastPanel = panel
        panel.show(centerX: strip.midX, above: strip, duration: Self.toastDuration)
    }

    // MARK: Store updates

    /// Called on every store change (AppDelegate.storeDidChange) and tiling change.
    func refresh() {
        guard !isTornDown else { return }
        guard pcMode.display != nil, pcMode.plan != nil else {
            if sessionActive { endSession() }
            return
        }
        sessionActive = true
        updateModel()
        updateContext()
    }

    /// Every PC Mode window poll: the windowed-style taskbar follows the scrcpy window.
    func windowsPolled() {
        locateScrcpyWindow()
    }

    /// App termination: close every panel and stop observing.
    func tearDown() {
        isTornDown = true
        let hadSession = sessionActive
        sessionActive = false
        observers.forEach { NotificationCenter.default.removeObserver($0) }
        workspaceObservers.forEach { NSWorkspace.shared.notificationCenter.removeObserver($0) }
        observers.removeAll()
        workspaceObservers.removeAll()
        dismissPopovers(animated: false)
        taskbarPanel?.orderOut(nil)
        toastPanel?.hide(animated: false)
        if hadSession { extras.endSession() }
    }

    func isPinned(_ package: String) -> Bool { pinned.contains(package) }

    private func endSession() {
        sessionActive = false
        optimisticFocus = nil
        scrcpyWindowFrame = nil
        dismissPopovers(animated: false)
        taskbarPanel?.orderOut(nil)
        toastPanel?.hide(animated: false)
        tiling.reset()
        model.set(\.items, [])
        model.set(\.windows, [])
        model.set(\.focusedTaskId, nil)
        model.set(\.layout, nil)
        model.set(\.isOverviewOpen, false)
        model.set(\.isDrawerOpen, false)
        model.tray.set(\.isNotificationsOpen, false)
        model.tray.set(\.isQuickSettingsOpen, false)
        drawerModel.set(\.query, "")
        tray.endSession()
        extras.endSession()
        setContextActive(false)
    }

    private func updateModel() {
        let windows = pcMode.windows
        var focusedId = TaskbarItems.focusedWindow(in: windows)?.taskId
        if let o = optimisticFocus {
            let pending = o.until > Date() && windows.contains { $0.taskId == o.taskId }
            if !pending || focusedId == o.taskId {
                optimisticFocus = nil
            } else {
                focusedId = o.taskId
            }
        }
        let items = TaskbarItems.make(pinned: pinned, windows: windows, focusedTaskId: focusedId)
        let labels = catalogLabels(for: Set(items.map(\.package)))
        let icons = appCatalog.icons
        func label(_ package: String) -> String { labels[package] ?? Self.fallbackLabel(package) }

        model.set(\.items, items.map { item in
            let top = item.taskIds.first.flatMap { id in windows.first { $0.taskId == id } }
            return TaskbarAppEntry(item: item, label: label(item.package), icon: icons[item.package],
                                   isMaximized: top.map(tiling.isMaximized) ?? false)
        })
        model.set(\.windows, windows.map {
            TaskbarWindowEntry(window: $0, label: label($0.package), icon: icons[$0.package], isFocused: $0.taskId == focusedId,
                               isMaximized: tiling.isMaximized($0))
        })
        model.set(\.focusedTaskId, focusedId)
        model.set(\.layout, tiling.layout)
        model.set(\.autoTile, tiling.autoTile)
        model.set(\.pinnedFull, pinned.isFull)
        model.set(\.onDesktop, pcMode.desktopIcons.packages.map(Set.init))
        fillDesktop()
        model.set(\.isOverviewOpen, overviewPanel.map { $0.isVisible && !$0.isDismissing } ?? false)
        let drawerOpen = drawerPanel.map { $0.isVisible && !$0.isDismissing } ?? false
        model.set(\.isDrawerOpen, drawerOpen)
        if drawerOpen { updateDrawerModel() }
        model.tray.set(\.gameMode, offersGameMode(in: windows, focused: focusedId))
        tray.update(model.tray)
        extras.update()
    }

    /// A phone whose desktop was never arranged gets a few icons as soon as its apps are known.
    private func fillDesktop() {
        guard pcMode.desktopIcons.wantsFirst, !appCatalog.apps.isEmpty else { return }
        updateDrawerModel()
        pcMode.desktopIcons.putFirst(FirstDesktopIcons.pick(pinned: pinned.packages,
                                                            apps: drawerModel.apps.map { ($0.package, $0.category) }))
    }

    private func catalogLabels(for packages: Set<String>) -> [String: String] {
        var out: [String: String] = [:]
        guard !packages.isEmpty else { return out }
        for app in appCatalog.apps where packages.contains(app.package) && !app.label.isEmpty && out[app.package] == nil {
            out[app.package] = app.label
        }
        return out
    }

    /// `com.android.settings` -> `Settings`.
    static func fallbackLabel(_ package: String) -> String {
        guard let last = package.split(separator: ".").last, let first = last.first else { return package }
        return first.uppercased() + last.dropFirst()
    }

    // MARK: Context

    private func observeContext() {
        let ws = NSWorkspace.shared.notificationCenter
        workspaceObservers.append(ws.addObserver(forName: NSWorkspace.didActivateApplicationNotification, object: nil,
                                                 queue: .main) { [weak self] note in
            let pid = (note.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication)?.processIdentifier
            MainActor.assumeIsolated { self?.applicationActivated(pid: pid) }
        })
        let names: [Notification.Name] = [
            NSApplication.didBecomeActiveNotification, NSApplication.didResignActiveNotification,
            NSWindow.didBecomeKeyNotification, NSWindow.didResignKeyNotification,
        ]
        for name in names {
            observers.append(NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.contextMayHaveChanged() }
            })
        }
        observers.append(NotificationCenter.default.addObserver(forName: NSApplication.didChangeScreenParametersNotification,
                                                                object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.screensChanged() }
        })
    }

    /// R-35: a monitor unplug, rearrange or resolution change. The taskbar and popovers sit on
    /// coordinates planned at start; when the screens no longer give that plan, the session ends
    /// with a clear message instead of drawing on a screen that is gone.
    private func screensChanged() {
        guard sessionActive else { return }
        if pcMode.screenLayoutStillMatchesPlan() {
            applyVisibility()
        } else {
            pcMode.stop(reason: "The display PC Mode was running on changed. Start PC Mode again.")
        }
    }

    private func contextMayHaveChanged() {
        guard sessionActive else { return }
        updateContext()
    }

    /// Switching to another app (Cmd-Tab included, which no click monitor sees) closes the popovers,
    /// so the PC Mode context ends with it.
    private func applicationActivated(pid: pid_t?) {
        guard sessionActive else { return }
        if let pid, pid != ProcessInfo.processInfo.processIdentifier, pid != scrcpy.pid(for: .desktop) {
            dismissPopovers(animated: true)
        }
        updateContext()
    }

    private func updateContext() {
        let active = sessionActive && computeContextActive()
        if active != contextActive {
            setContextActive(active)
            if active { locateScrcpyWindow() }
        }
        applyVisibility()
    }

    /// PC Mode shortcuts are registered only while the context is active (`onContextChange`), so
    /// they never shadow other apps' shortcuts.
    private func setContextActive(_ active: Bool) {
        guard active != contextActive else { return }
        contextActive = active
        onContextChange?(active)
    }

    private func computeContextActive() -> Bool {
        if let pid = scrcpy.pid(for: .desktop), NSWorkspace.shared.frontmostApplication?.processIdentifier == pid {
            return true
        }
        if popovers.contains(where: \.isVisible) { return true }
        if NSApp.isActive, let key = NSApp.keyWindow, isPcModePanel(key) { return true }
        return false
    }

    private func isPcModePanel(_ window: NSWindow) -> Bool {
        window === taskbarPanel || popovers.contains { $0 === window }
    }

    // MARK: Placement

    private func applyVisibility() {
        guard sessionActive, contextActive, let frame = targetFrame() else {
            taskbarPanel?.orderOut(nil)
            return
        }
        let panel = ensurePanel()
        if panel.frame != frame { panel.setFrame(frame, display: true) }
        if !panel.isVisible { panel.orderFrontRegardless() }
    }

    /// The planner's strip for the full-screen style; for the windowed style, right under the
    /// scrcpy window once it has been found.
    private func targetFrame() -> CGRect? {
        guard let plan = pcMode.plan else { return nil }
        guard !plan.borderless, let window = scrcpyWindowFrame else { return plan.taskbarFrame }
        let visible = NSScreen.screens.first { $0.frame.intersects(window) }?.visibleFrame
        return TaskbarPlacement.strip(under: window, height: PcModeStyle.taskbarHeight, visibleFrame: visible)
    }

    private func locateScrcpyWindow() {
        guard sessionActive, let plan = pcMode.plan, !plan.borderless, !locating,
              let pid = scrcpy.pid(for: .desktop) else { return }
        locating = true
        Task { [weak self] in
            let found = await ScrcpyWindowLocator.locate(pid: pid)
            guard let self else { return }
            self.locating = false
            guard self.sessionActive, let found, let frame = ScrcpyWindowLocator.appKitFrame(of: found),
                  frame != self.scrcpyWindowFrame else { return }
            self.scrcpyWindowFrame = frame
            self.applyVisibility()
        }
    }

    private func ensurePanel() -> TaskbarPanel {
        if let panel = taskbarPanel { return panel }
        PixelFonts.registerIfNeeded()
        let panel = TaskbarPanel(rootView: TaskbarView(model: model))
        panel.onScroll = { [weak self] event in self?.extras.scrolled(event) }
        taskbarPanel = panel
        return panel
    }

    // MARK: Popovers

    /// Creates a popover that takes part in the PC Mode context (used by the Overview, and by the
    /// App Drawer, notifications and Quick Settings).
    func makePopover<Content: View>(rootView: Content, width: CGFloat) -> TaskbarPopoverPanel {
        let panel = TaskbarPopoverPanel(rootView: rootView, width: width)
        panel.onDismiss = { [weak self] in self?.popoverDidDismiss() }
        popovers.append(panel)
        return panel
    }

    /// Shows `popover` above the taskbar control `anchor`, closing any other popover.
    func present(_ popover: TaskbarPopoverPanel, anchor: TaskbarAnchor) {
        guard sessionActive, let strip = taskbarPanel?.frame ?? targetFrame() else { return }
        showExclusively(popover) {
            let x = strip.minX + (model.anchors[anchor]?.midX ?? strip.width / 2)
            popover.show(anchorX: x, above: strip)
        }
    }

    /// Shows `popover` with its right edge `inset` points from the taskbar's right end (Quick
    /// Settings), closing any other popover.
    func present(_ popover: TaskbarPopoverPanel, trailingInset inset: CGFloat) {
        guard sessionActive, let strip = taskbarPanel?.frame ?? targetFrame() else { return }
        showExclusively(popover) {
            popover.show(trailingEdge: strip.maxX - inset, above: strip)
        }
    }

    /// Shows `popover` in the middle of the PC Mode window (window switcher, list of shortcuts), closing
    /// any other popover.
    func presentCentred(_ popover: TaskbarPopoverPanel) {
        guard sessionActive, let area = pcModeArea() else { return }
        popover.centre = area
        showExclusively(popover) {
            popover.fitToContent()
            popover.show(size: popover.frame.size, centeredIn: area)
        }
    }

    /// The taskbar's place on the screen while PC Mode runs.
    var strip: CGRect? { sessionActive && !isTornDown ? taskbarPanel?.frame ?? targetFrame() : nil }
    var isToastVisible: Bool { toastPanel?.isVisible ?? false }
    var isPopoverOpen: Bool { popovers.contains { $0.isVisible && !$0.isDismissing } }
    /// Also while it fades out.
    var isOverviewVisible: Bool { overviewPanel?.isVisible ?? false }

    /// Closes every other popover (without handing focus back to scrcpy), then runs `show`.
    private func showExclusively(_ popover: TaskbarPopoverPanel, _ show: () -> Void) {
        presenting = true
        for other in popovers where other !== popover && other.isVisible { other.dismiss(animated: false) }
        presenting = false
        show()
        refresh()
    }

    /// Opens `popover`, or closes it when it is open (or was just closed by this same click).
    func toggle(_ popover: TaskbarPopoverPanel, anchor: TaskbarAnchor) {
        if popover.isVisible && !popover.isDismissing {
            popover.dismiss()
        } else if !popover.wasJustDismissed {
            present(popover, anchor: anchor)
        }
    }

    func dismissPopovers(animated: Bool) {
        popovers.filter(\.isVisible).forEach { $0.dismiss(animated: animated) }
    }

    /// Closes every popover without handing focus back to scrcpy: the user is leaving PC Mode's
    /// panels (Quick Settings' Settings button opens the Workspace; Stop PC Mode ends the session).
    func dismissPopoversKeepingFocus() {
        presenting = true
        dismissPopovers(animated: false)
        presenting = false
        refresh()
    }

    private func popoverDidDismiss() {
        if !presenting && !popovers.contains(where: { $0.isVisible && !$0.isDismissing }) {
            reactivateScrcpy()
        }
        refresh()
    }

    private func ensureOverview() -> TaskbarPopoverPanel {
        if let panel = overviewPanel { return panel }
        let panel = makePopover(rootView: TaskbarOverviewView(model: model, extras: extras, pictures: extras.pictures),
                                width: TaskbarOverviewView.width)
        overviewPanel = panel
        return panel
    }

    // MARK: App Drawer

    private func ensureDrawer() -> TaskbarPopoverPanel {
        if let panel = drawerPanel { return panel }
        let panel = makePopover(rootView: AppDrawerView(model: drawerModel), width: drawerModel.size.width)
        // Key as soon as it shows, so typing goes straight to the search field while scrcpy
        // stays the active app.
        panel.becomesKeyOnlyIfNeeded = false
        panel.becomesKeyOnShow = true
        drawerPanel = panel
        return panel
    }

    /// The App Drawer button and its shortcut (⌃⌥Space by default). A click on the button has
    /// already closed an open drawer on mouse-down (outside click), so the button must not reopen
    /// it; the shortcut may.
    func toggleAppDrawer(fromHotkey: Bool) {
        let panel = ensureDrawer()
        if panel.isVisible && !panel.isDismissing {
            panel.dismiss()
        } else if fromHotkey || !panel.wasJustDismissed {
            openDrawer(panel)
        }
    }

    private func openDrawer(_ panel: TaskbarPopoverPanel) {
        guard sessionActive, let area = pcModeArea() else { return }
        let tunnel = environment.tunnel
        // The drawer lists every launchable app, system apps included (Settings, File Manager,
        // Camera, Clock, ...); an older user-apps-only list is fetched again.
        if (appCatalog.apps.isEmpty || !appCatalog.includesSystemApps), !appCatalog.isLoading, tunnel.state == .active {
            appCatalog.refresh(device: tunnel.deviceModel)
        }
        let size = AppDrawerGeometry.size(for: area)
        drawerModel.set(\.size, size)
        drawerModel.set(\.query, "")
        drawerModel.set(\.filter, .all)
        drawerModel.set(\.category, nil)
        updateDrawerModel()
        drawerModel.openCount += 1
        // The user may have removed some on the desktop itself.
        pcMode.desktopIcons.refresh()
        showExclusively(panel) { panel.show(size: size, centeredIn: area) }
    }

    /// The PC Mode window in AppKit coordinates: the located scrcpy window (windowed style), else
    /// the planned window rect.
    func pcModeArea() -> CGRect? {
        guard let plan = pcMode.plan else { return nil }
        if !plan.borderless, let frame = scrcpyWindowFrame { return frame }
        guard let primary = NSScreen.screens.first else { return nil }
        let window = CGRect(x: plan.windowX, y: plan.windowY, width: plan.windowWidth, height: plan.windowHeight)
        return TaskbarPlacement.appKitRect(fromCG: window, primaryScreenHeight: primary.frame.height)
    }

    /// Feeds the drawer from the catalog and the pins. Tiles are rebuilt only when the catalog
    /// changed (each store change calls this while the drawer is open).
    private func updateDrawerModel() {
        let apps = appCatalog.apps
        let icons = appCatalog.icons
        if drawerSourceApps != apps || drawerSourceIconCount != icons.count {
            drawerSourceApps = apps
            drawerSourceIconCount = icons.count
            var seen = Set<String>()
            var entries: [AppDrawerEntry] = []
            for app in apps where AndroidName.isValidPackage(app.package) && seen.insert(app.package).inserted {
                let label = app.label.isEmpty ? Self.fallbackLabel(app.package) : app.label
                entries.append(AppDrawerEntry(package: app.package, label: label, icon: icons[app.package],
                                              isSystem: app.isSystem,
                                              category: .of(label: label, package: app.package, isSystem: app.isSystem,
                                                            isGame: app.isGame),
                                              searchKey: AppSearchKey(label: label, package: app.package)))
            }
            entries.sort { $0.label.localizedStandardCompare($1.label) == .orderedAscending }
            drawerModel.set(\.apps, entries)
        }
        drawerModel.set(\.installedCount, apps.count)
        drawerModel.set(\.pinned, Set(pinned.packages))
        drawerModel.set(\.recent, recent.packages)
        drawerModel.set(\.pinnedFull, pinned.isFull)
        drawerModel.set(\.onDesktop, pcMode.desktopIcons.packages.map(Set.init))
        drawerModel.set(\.isLoading, appCatalog.isLoading)
        drawerModel.set(\.catalogError, appCatalog.lastError)
    }

    /// The App Drawer's key chip and button tooltip follow the drawer's current shortcut. PC Mode
    /// shortcuts macOS refused to register (`failed`) are named in the tooltip, and a refused
    /// drawer shortcut dims the chip.
    func updateShortcutNotes(failed: [ShortcutAction], store: ShortcutStore) {
        shortcutList.update(bindings: store.bindings(in: .pcMode), unavailable: Set(failed))
        let drawerKey = store.combo(for: .pcToggleAppDrawer)?.displayString
        drawerModel.set(\.shortcutLabel, drawerKey)
        let drawerFailed = failed.contains(.pcToggleAppDrawer)
        drawerModel.set(\.shortcutNote, drawerFailed
            ? "\(drawerKey ?? "This shortcut") is already used by macOS or another app (often Keyboard Shortcuts › Input Sources). Use the button in the taskbar, or choose other keys in Conduit's Settings › Shortcuts."
            : nil)
        let title = drawerKey.map { "All apps  \($0)" } ?? "All apps"
        guard !failed.isEmpty else {
            model.set(\.drawerHelp, title)
            return
        }
        let keys = failed.compactMap { store.combo(for: $0)?.displayString }.joined(separator: ", ")
        model.set(\.drawerHelp, "\(drawerFailed ? "All apps" : title)\nThese keys are taken by macOS or another app: \(keys)")
    }

    // MARK: AppDrawerActions

    /// Focuses the app's window when it already runs on the PC Mode display; otherwise opens it
    /// through the launch trampoline, in the active layout's master slot (Auto-Tile then moves the
    /// others) or the phone's cascade when Floating.
    func launchFromDrawer(_ package: String) {
        guard sessionActive, AndroidName.isValidPackage(package) else { return }
        drawerPanel?.dismiss()
        open(package)
    }

    /// Shows the app's window when it has one, or opens it.
    func open(_ package: String) {
        guard sessionActive, AndroidName.isValidPackage(package) else { return }
        if let window = pcMode.windows.first(where: { $0.package == package }) {
            noteOpened(package)
            focus(window)
        } else {
            openNew(package)
        }
    }

    private func openNew(_ package: String) {
        noteOpened(package)
        // PcModeController.perform asks for fast polls once the launch went through.
        pcMode.launch(package: package, bounds: tiling.slotForNewWindow())
        reactivateScrcpy()
    }

    private func noteOpened(_ package: String) {
        recent.opened(package)
        UserDefaults.standard.set(recent.packages, forKey: DefaultsKey.pcModeRecentPackages.rawValue)
    }

    func togglePinFromDrawer(_ package: String) {
        togglePin(package)
    }

    func toggleDesktopIcon(_ package: String) {
        pcMode.desktopIcons.toggle(package)
    }

    // MARK: Keyboard shortcuts

    /// A PC Mode shortcut was pressed (only delivered while the context is active).
    func performShortcut(_ action: ShortcutAction) {
        guard sessionActive, contextActive, action.scope == .pcMode, !extras.perform(action) else { return }
        // Window shortcuts act on the PC Mode desktop, so an open drawer or Overview closes first.
        func act(_ body: () -> Void) {
            dismissPopovers(animated: true)
            body()
            reactivateScrcpy()
        }
        switch action {
        case .pcToggleAppDrawer:
            toggleAppDrawer(fromHotkey: true)
        case .pcSnapLeft, .pcSnapRight:
            guard let window = focusedWindow() else { return }
            act { tiling.snap(action == .pcSnapLeft ? .left : .right, window: window) }
        case .pcMonocle:
            guard let window = focusedWindow() ?? pcMode.windows.first else { return }
            act {
                setOptimisticFocus(window.taskId)
                tiling.monocle(window: window)
            }
        case .pcLayout1, .pcLayout2, .pcLayout3, .pcLayout4, .pcLayout5:
            // Re-applies an active layout instead of toggling to Floating like the switcher.
            guard let layout = action.tileLayout else { return }
            act { tiling.apply(layout) }
        case .pcFocusNext, .pcFocusPrevious:
            let windows = pcMode.windows
            let target = action == .pcFocusNext
                ? WindowCycle.next(windows: windows, focused: model.focusedTaskId)
                : WindowCycle.previous(windows: windows, focused: model.focusedTaskId)
            guard let target else { return }
            act { focus(target) }
        case .pcCloseWindow:
            guard let window = focusedWindow() else { return }
            act { pcMode.close(window) }
        case .pcMinimizeWindow:
            guard let window = focusedWindow(), window.isVisible else { return }
            act {
                if optimisticFocus?.taskId == window.taskId { optimisticFocus = nil }
                pcMode.minimize(window)
            }
        case .pcBack:
            act { pcMode.back() }
        case .pcHome:
            act {
                optimisticFocus = nil
                pcMode.showDesktop()
            }
        case .pcOverview:
            toggleOverview()
        case .pcQuickSettings:
            toggleQuickSettings()
        case .pcNotifications:
            toggleNotifications()
        case .pcScreenshot:
            screenshotToClipboard()
        case .pcScreenOff:
            tray.toggleScreenOff { [weak self] error, isOff in
                self?.showToast(error ?? (isOff ? "Phone screen off" : "Phone screen on"))
            }
        case .pcGameMode:
            toggleGameMode()
        case .pcStop:
            tray.stopPcMode()
        default:
            break
        }
    }

    func shortcutReleased(_ action: ShortcutAction) {
        extras.released(action)
    }

    /// Copies the PC Mode display to the Mac clipboard and says so in the toast.
    private func screenshotToClipboard() {
        let pcMode = self.pcMode
        let clipboard = environment.clipboard
        Task { [weak self] in
            let error = await pcMode.copyScreenshot(to: clipboard)
            self?.showToast(error ?? "Screenshot copied")
        }
    }

    /// The focused window as the taskbar shows it (including a focus clicked a moment ago).
    private func focusedWindow() -> PhoneTask? {
        guard let id = model.focusedTaskId else { return nil }
        return pcMode.windows.first { $0.taskId == id }
    }

    /// Hands keyboard focus back to scrcpy after a popover closed or a taskbar action, unless the
    /// user switched to another app meanwhile or is still using a popover.
    func reactivateScrcpy() {
        guard sessionActive, !popovers.contains(where: { $0.isVisible && !$0.isDismissing }),
              let pid = scrcpy.pid(for: .desktop), let app = NSRunningApplication(processIdentifier: pid) else { return }
        let front = NSWorkspace.shared.frontmostApplication?.processIdentifier
        guard front == nil || front == pid || front == ProcessInfo.processInfo.processIdentifier else { return }
        if #available(macOS 14.0, *) {
            app.activate()
        } else {
            app.activate(options: .activateIgnoringOtherApps)
        }
    }

    // MARK: TaskbarActions

    func toggleDrawer() {
        toggleAppDrawer(fromHotkey: false)
    }

    /// The pointer goes to the window, so nothing may be open above it.
    func toggleGameMode() {
        dismissPopovers(animated: true)
        environment.gameMode.togglePcMode()
        reactivateScrcpy()
    }

    /// Offered while a game is in front and it can be switched on; always while it is on.
    private func offersGameMode(in windows: [PhoneTask], focused: Int?) -> Bool? {
        let game = environment.gameMode
        if game.isOnInPcMode { return true }
        guard let front = windows.first(where: { $0.taskId == focused })?.package,
              appCatalog.apps.contains(where: { $0.package == front && $0.isGame }), game.pcModeProblem == nil else { return nil }
        return false
    }

    func toggleOverview() {
        let panel = ensureOverview()
        if !panel.isVisible, !panel.wasJustDismissed { extras.startPictures() }
        toggle(panel, anchor: .overview)
    }

    func showDesktop() {
        optimisticFocus = nil
        pcMode.showDesktop()
        reactivateScrcpy()
    }

    func goBack() {
        pcMode.back()
        reactivateScrcpy()
    }

    func click(_ item: TaskbarItem) {
        switch item.click {
        case .launch, .focus: activate(item)
        case .minimize: toggleMinimize(item)
        case .choose: chooseWindow(of: item)
        }
    }

    /// The app has several windows: a menu at the pointer lists them.
    private func chooseWindow(of item: TaskbarItem) {
        let menu = NSMenu()
        menu.autoenablesItems = false
        for entry in model.windows where entry.window.package == item.package {
            let row = WindowMenuItem(title: "\(entry.label) · \(entry.subtitle)") { [weak self] in self?.focusWindow(entry.window) }
            row.state = entry.isFocused ? .on : .off
            menu.addItem(row)
        }
        var point = NSEvent.mouseLocation
        // Pressed by VoiceOver, with the pointer elsewhere.
        if let strip, !strip.contains(point) { point = CGPoint(x: strip.midX, y: strip.maxY) }
        menu.popUp(positioning: nil, at: point, in: nil)
    }

    func activate(_ item: TaskbarItem) {
        if let window = topWindow(of: item) {
            focus(window)
        } else if item.isPinned {
            openNew(item.package)
        }
    }

    func closeTopWindow(of item: TaskbarItem) {
        if let window = topWindow(of: item) { closeWindow(window) }
    }

    func focusWindow(_ window: PhoneTask) {
        overviewPanel?.dismiss()
        focus(window)
    }

    func closeWindow(_ window: PhoneTask) {
        pcMode.close(window)
        reactivateScrcpy()
    }

    func snap(_ side: TileSnap, item: TaskbarItem) {
        guard let window = topWindow(of: item) else { return }
        focus(window)
        tiling.snap(side, window: window)
    }

    func monocle(_ item: TaskbarItem) {
        guard let window = topWindow(of: item) else { return }
        setOptimisticFocus(window.taskId)
        tiling.monocle(window: window)
        reactivateScrcpy()
    }

    func toggleMinimize(_ item: TaskbarItem) {
        guard let window = topWindow(of: item) else { return }
        toggleMinimizeWindow(window)
    }

    func toggleMaximize(_ item: TaskbarItem) {
        guard let window = topWindow(of: item) else { return }
        toggleMaximizeWindow(window)
    }

    /// A visible window goes behind the desktop; a minimized one comes back (focus).
    func toggleMinimizeWindow(_ window: PhoneTask) {
        if window.isVisible {
            if optimisticFocus?.taskId == window.taskId { optimisticFocus = nil }
            pcMode.minimize(window)
            reactivateScrcpy()
        } else {
            focus(window)
        }
    }

    /// Maximize (or Restore Size) the window, bringing it to the front first.
    func toggleMaximizeWindow(_ window: PhoneTask) {
        focus(window)
        tiling.toggleMaximize(window: window)
    }

    func snapWindow(_ side: TileSnap, window: PhoneTask) {
        focus(window)
        tiling.snap(side, window: window)
    }

    func togglePin(_ package: String) {
        pinned.toggle(package)
        UserDefaults.standard.set(pinned.encoded(), forKey: PinnedApps.defaultsKey)
        refresh()
    }

    func selectLayout(_ layout: TileLayout) {
        tiling.toggle(layout)
        reactivateScrcpy()
    }

    func toggleNotifications() {
        tray.toggleNotifications()
    }

    func toggleQuickSettings() {
        tray.toggleQuickSettings()
    }

    func toggleCalendar() {
        extras.toggleCalendar()
    }

    func showShortcutList() {
        extras.toggleShortcutList()
    }

    func focus(_ window: PhoneTask) {
        setOptimisticFocus(window.taskId)
        tiling.noteFocused(taskId: window.taskId)
        pcMode.focus(tiling.raising(window))
        reactivateScrcpy()
    }

    private func setOptimisticFocus(_ taskId: Int) {
        optimisticFocus = (taskId, Date().addingTimeInterval(Self.optimisticFocusLifetime))
        if sessionActive { updateModel() }
    }

    private func topWindow(of item: TaskbarItem) -> PhoneTask? {
        guard let id = item.taskIds.first else { return nil }
        return pcMode.windows.first { $0.taskId == id }
    }
}

/// A menu row that runs a closure.
private final class WindowMenuItem: NSMenuItem {
    private let run: () -> Void

    init(title: String, run: @escaping () -> Void) {
        self.run = run
        super.init(title: title, action: #selector(chosen), keyEquivalent: "")
        target = self
    }

    @available(*, unavailable)
    required init(coder: NSCoder) { fatalError("not used") }

    @objc private func chosen() { run() }
}
