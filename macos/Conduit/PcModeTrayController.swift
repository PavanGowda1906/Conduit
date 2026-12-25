import AppKit
import Combine
import ConduitHelpers
import SwiftUI

/// The PC Mode taskbar's right zone: the bell's unread count and the notifications popover, the
/// route and battery pill, and the Quick Settings panel. Owned by `PcModeTaskbarController`, whose
/// `refresh()` feeds it on every store change; its popovers are registered with the taskbar so
/// they count as PC Mode context. Notification content stays in memory (never logged or saved);
/// phone, adb and file work runs in Tasks, never blocking the main actor.
@MainActor
final class PcModeTrayController: NotificationsPopoverActions, QuickSettingsActions {
    let notificationsModel = NotificationsPopoverModel()
    let quickSettingsModel = QuickSettingsModel()

    private unowned let taskbar: PcModeTaskbarController
    private let environment: AppEnvironment
    private let tiling: PcModeTilingController
    private var notificationsPanel: TaskbarPopoverPanel?
    private var quickSettingsPanel: TaskbarPopoverPanel?
    private var wasNotificationsOpen = false
    private var unread = NotificationUnread()
    /// Cards dismissed here, hidden until the phone's removal arrives.
    private var dismissedKeys: Set<String> = []
    /// The route strings are rebuilt only when the tunnel's route or ping changed.
    private var routeKey: RouteKey?
    private var routeIcon = "link_off"
    private var routeBadge: String?
    /// Volume keys run one after another, in click order; PC Mode ending drops the rest (R-32).
    private var volumeQueue = SerialTaskQueue()
    private var pendingVolumeSteps = 0
    /// The newest level of the volume shortcuts that is not on its way yet.
    private var wantedVolume: Int?
    /// A newer level is on its way than the one just answered.
    var hasWaitingVolume: Bool { wantedVolume != nil }
    private var messageTask: Task<Void, Never>?
    private var screenshotResetTask: Task<Void, Never>?
    /// A mount started from Quick Settings; its failure is reported there.
    private var mountRequested = false
    /// Reads the phone's system controls while Quick Settings is open.
    private var systemPoll: Task<Void, Never>?
    /// When each unconfirmed change was sent; past `pendingLifetime` the read-back wins.
    private var pendingSince: [PhoneSystemToggle: Date] = [:]
    private var ringerPendingSince: Date?
    /// A system change waiting for the user's OK in the confirmation card.
    private var confirmationTarget: (toggle: PhoneSystemToggle, on: Bool)?
    private static let pendingLifetime: TimeInterval = 8
    private static let systemPollInterval: Duration = .seconds(3)

    private struct RouteKey: Equatable {
        let state: ConnState
        let route: ActiveRoute
        let ping: UInt64?
    }

    /// Quick Settings sits this far from the taskbar's right end (Stitch: 16 px).
    private static let quickSettingsInset = PcModeStyle.spaceLG

    init(taskbar: PcModeTaskbarController, environment: AppEnvironment, tiling: PcModeTilingController) {
        self.taskbar = taskbar
        self.environment = environment
        self.tiling = tiling
        notificationsModel.actions = self
        quickSettingsModel.actions = self
        subscribeLiveValues()
    }

    // MARK: Live values (R-44)

    private var liveSubscriptions: Set<AnyCancellable> = []

    /// Latency, battery and Now Playing no longer go through the app-wide store change (Task 11),
    /// so the tray follows their small models itself, and only while PC Mode runs.
    private func subscribeLiveValues() {
        let changed = { [weak self] in
            // @Published emits before the new value lands: read it on the next main-queue turn.
            DispatchQueue.main.async {
                MainActor.assumeIsolated { self?.liveValuesChanged() }
            }
        }
        environment.tunnel.latency.$pingMillis.removeDuplicates().sink { _ in changed() }.store(in: &liveSubscriptions)
        environment.telemetry.batteryModel.$battery.removeDuplicates().sink { _ in changed() }.store(in: &liveSubscriptions)
        environment.telemetry.mediaModel.$media.removeDuplicates().sink { _ in changed() }.store(in: &liveSubscriptions)
    }

    private func liveValuesChanged() {
        guard environment.pcMode.display != nil else { return }
        updateLiveFields(taskbar.model.tray)
        if isOpen(quickSettingsPanel) { updateQuickSettingsModel() }
    }

    private func updateLiveFields(_ model: TaskbarTrayModel) {
        updateRoute()
        let connected = environment.tunnel.state == .active
        model.set(\.routeText, connected ? routeBadge : nil)
        model.set(\.routeIcon, connected ? routeIcon : nil)
        let battery = environment.telemetry.battery
        model.set(\.batteryPercent, battery.map { Int($0.levelPct) })
        model.set(\.batteryCharging, battery?.isCharging ?? false)
    }

    // MARK: Updates

    /// Every taskbar refresh while PC Mode runs: tray fields, and the open popover's content.
    func update(_ model: TaskbarTrayModel) {
        let notificationsOpen = isOpen(notificationsPanel)
        let quickSettingsOpen = isOpen(quickSettingsPanel)
        let store = environment.notifications
        var candidates: [String: Int64] = [:]
        for item in store.active.values where !item.isQuiet { candidates[item.key] = item.postTimeMs }
        model.set(\.unreadCount, unread.update(active: candidates, viewing: notificationsOpen))

        updateLiveFields(model)
        model.set(\.isNotificationsOpen, notificationsOpen)
        model.set(\.isQuickSettingsOpen, quickSettingsOpen)

        if notificationsOpen {
            updateNotificationsModel()
        } else if wasNotificationsOpen {
            // Closing the popover drops any reply draft.
            notificationsModel.resetTransientState()
        }
        wasNotificationsOpen = notificationsOpen
        if quickSettingsOpen {
            updateQuickSettingsModel()
            startSystemPolling()
        } else {
            stopSystemPolling()
        }
        reportMountFailure()
    }

    /// PC Mode ended: nothing of the session's tray state is kept except the seen notifications.
    func endSession() {
        volumeQueue.cancelAll()
        volumeQueue = SerialTaskQueue()
        pendingVolumeSteps = 0
        wantedVolume = nil
        wasNotificationsOpen = false
        notificationsModel.resetTransientState()
        dismissedKeys = []
        messageTask?.cancel()
        screenshotResetTask?.cancel()
        stopSystemPolling()
        pendingSince = [:]
        ringerPendingSince = nil
        confirmationTarget = nil
        let m = quickSettingsModel
        m.set(\.message, nil)
        m.set(\.screenshot, .idle)
        m.set(\.volume, nil)
        m.set(\.system, PhoneSystemState())
        m.set(\.systemLoaded, false)
        m.set(\.pendingToggles, [:])
        m.set(\.pendingRinger, nil)
        m.set(\.confirmation, nil)
        mountRequested = false
    }

    private func isOpen(_ panel: TaskbarPopoverPanel?) -> Bool {
        panel.map { $0.isVisible && !$0.isDismissing } ?? false
    }

    private func updateRoute() {
        let tunnel = environment.tunnel
        let key = RouteKey(state: tunnel.state, route: tunnel.activeRoute, ping: tunnel.lastPingMillis)
        guard key != routeKey else { return }
        routeKey = key
        routeIcon = tunnel.routeIconName
        routeBadge = tunnel.routeBadge
    }

    // MARK: Notifications popover

    func toggleNotifications() {
        let panel = ensureNotificationsPanel()
        if !isOpen(panel) && !panel.wasJustDismissed {
            // Fill the cards before the panel measures itself.
            updateNotificationsModel()
        }
        taskbar.toggle(panel, anchor: .notifications)
    }

    private func ensureNotificationsPanel() -> TaskbarPopoverPanel {
        if let panel = notificationsPanel { return panel }
        let panel = taskbar.makePopover(rootView: NotificationsPopoverView(model: notificationsModel),
                                        width: NotificationsPopoverView.width)
        notificationsPanel = panel
        return panel
    }

    private func updateNotificationsModel() {
        let store = environment.notifications
        let icons = environment.appCatalog.icons
        let active = store.active
        dismissedKeys = dismissedKeys.filter { active[$0] != nil }
        // Alerts only (newest first); ongoing and silent rows stay in the workspace's Alerts list.
        let cards = store.alerting
            .filter { !dismissedKeys.contains($0.key) }
            .map { NotificationCardEntry(item: $0, icon: icons[$0.package]) }
        let m = notificationsModel
        m.set(\.cards, cards)
        m.set(\.listenerNote, (!store.isLive || store.listenerBound == false) ? store.statusLine : nil)
        let shown = Set(cards.map(\.key))
        if let key = m.replyingKey, !shown.contains(key) { m.cancelReply() }
        m.set(\.busyKeys, m.busyKeys.intersection(shown))
        m.set(\.errors, m.errors.filter { shown.contains($0.key) })
    }

    func replyToNotification(key: String, text: String) {
        let m = notificationsModel
        let reply = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !reply.isEmpty, !m.busyKeys.contains(key) else { return }
        m.busyKeys.insert(key)
        m.errors[key] = nil
        let store = environment.notifications
        Task { [weak self] in
            let error = await store.toastReply(key: key, text: reply)
            m.busyKeys.remove(key)
            if let error {
                m.errors[key] = error
            } else if m.replyingKey == key {
                m.cancelReply()
            }
            self?.taskbar.refresh()
        }
    }

    func dismissNotification(key: String) {
        let store = environment.notifications
        act(on: key) { [weak self] in
            let error = await store.toastDismissOnPhone(key: key)
            if error == nil { self?.dismissedKeys.insert(key) }
            return error
        }
    }

    func openNotification(package: String) {
        notificationsPanel?.dismiss()
        let catalog = environment.appCatalog
        let listed = catalog.includesSystemApps && !catalog.apps.isEmpty ? Set(catalog.apps.map(\.package)) : nil
        guard PcModeLaunch.canOpen(package, listed: listed, windows: environment.pcMode.windows) else {
            let name = environment.notifications.active.values.first { $0.package == package }?.fields.appName
            taskbar.showToast("\(name.flatMap { $0.isEmpty ? nil : $0 } ?? "This app") has no window to open")
            return
        }
        taskbar.open(package)
    }

    func pressNotificationButton(key: String, index: UInt8) {
        let store = environment.notifications
        act(on: key) { await store.toastInvoke(key: key, index: index) }
    }

    /// Marks the card busy meanwhile and shows on it why it did not work.
    private func act(on key: String, _ op: @escaping @MainActor () async -> String?) {
        let m = notificationsModel
        guard !m.busyKeys.contains(key) else { return }
        m.busyKeys.insert(key)
        m.errors[key] = nil
        Task { [weak self] in
            let error = await op()
            m.busyKeys.remove(key)
            if let error { m.errors[key] = error }
            self?.taskbar.refresh()
        }
    }

    func copyNotificationCode(key: String) {
        let store = environment.notifications
        guard let code = store.active[key]?.otp else { return }
        store.copyConcealedOTP(code)
        taskbar.showToast("Code copied")
    }

    func clearNotifications() {
        let m = notificationsModel
        guard !m.isClearing else { return }
        m.isClearing = true
        m.clearError = nil
        let store = environment.notifications
        Task { [weak self] in
            let error = await store.clearAll()
            m.isClearing = false
            guard let self else { return }
            if self.isOpen(self.notificationsPanel) {
                m.clearError = error
            } else if let error {
                self.taskbar.showToast(error)
            }
            self.taskbar.refresh()
        }
    }

    // MARK: Quick Settings

    func toggleQuickSettings() {
        let panel = ensureQuickSettingsPanel()
        if isOpen(panel) {
            panel.dismiss()
        } else if !panel.wasJustDismissed {
            updateQuickSettingsModel()
            loadVolume()
            taskbar.present(panel, trailingInset: Self.quickSettingsInset)
        }
    }

    private func ensureQuickSettingsPanel() -> TaskbarPopoverPanel {
        if let panel = quickSettingsPanel { return panel }
        let panel = taskbar.makePopover(rootView: QuickSettingsPanelView(model: quickSettingsModel),
                                        width: QuickSettingsPanelView.width)
        quickSettingsPanel = panel
        return panel
    }

    private func updateQuickSettingsModel() {
        let env = environment
        let m = quickSettingsModel
        let tunnel = env.tunnel
        let pcMode = env.pcMode
        updateRoute()
        let connected = tunnel.state == .active
        let battery = env.telemetry.battery.map { Int($0.levelPct) }

        m.set(\.deviceModel, tunnel.deviceModel.flatMap { $0.isEmpty ? nil : $0 } ?? "Phone")
        m.set(\.statusLine, PcModeTrayText.statusLine(route: sessionRouteName(), refreshRate: PcModeController.maxFPS,
                                                     batteryPercent: battery))
        if let media = env.telemetry.media, media.available {
            m.set(\.nowPlaying, QuickSettingsNowPlaying(title: media.title.isEmpty ? "Unknown title" : media.title,
                                                        artist: media.artist, isPlaying: media.isPlaying,
                                                        canPrevious: media.canPrev, canNext: media.canNext))
        } else {
            m.set(\.nowPlaying, nil)
        }
        m.set(\.isConnected, connected)
        m.set(\.routeIcon, connected ? routeIcon : "link_off")
        m.set(\.routeText, connected ? (routeBadge ?? tunnel.routeShortName) : "Offline")
        m.set(\.displayLine, pcMode.display.map { PcModeTrayText.displayLine(id: $0.displayId, width: $0.width, height: $0.height) })
        m.set(\.clipboardSync, env.clipboard.autoSyncEnabled)
        let mount: QuickSettingsMountState
        if env.mounts.isBusy {
            mount = .busy
        } else if env.mounts.mountedURL != nil {
            mount = .mounted
        } else {
            mount = connected ? .unmounted : .unavailable
        }
        m.set(\.mount, mount)
        m.set(\.screenOff, pcMode.isScreenOff)
        m.set(\.autoTile, tiling.autoTile)
        m.set(\.floatingAlerts, env.notifications.floatingAlertsEnabled)
        m.set(\.wallpaper, pcMode.canChangeWallpaper ? pcMode.wallpaper : nil)
        let scanner = QrScannerApps.pick(installed: Set(env.appCatalog.apps.map(\.package)))
        m.set(\.qrScannerAvailable, scanner != nil)
        m.set(\.qrScannerLabel, scanner.map { pkg in
            env.appCatalog.apps.first { $0.package == pkg }.map(\.label).flatMap { $0.isEmpty ? nil : $0 }
                ?? PcModeTaskbarController.fallbackLabel(pkg)
        })
    }

    func setWallpaper(_ wallpaper: PcModeWallpaper) {
        environment.pcMode.wallpaper = wallpaper
    }

    // MARK: Phone system controls

    /// Orders the periodic poll and the read-backs (R-40).
    private var systemReads = OrderedReads()

    private func startSystemPolling() {
        guard systemPoll == nil else { return }
        let pcMode = environment.pcMode
        systemPoll = Task { [weak self] in
            var failures = 0
            while !Task.isCancelled {
                guard let ticket = self?.systemReads.begin() else { return }
                let state = await pcMode.systemState()
                guard !Task.isCancelled, let self else { return }
                failures = state == nil ? failures + 1 : 0
                self.applySystemState(state, ticket: ticket)
                // R-40: back off while the phone does not answer; a cancelled sleep ends the loop.
                do {
                    try await Task.sleep(for: PollBackoff.delay(after: failures, interval: Self.systemPollInterval))
                } catch { return }
            }
        }
    }

    private func stopSystemPolling() {
        systemPoll?.cancel()
        systemPoll = nil
        if confirmationTarget != nil {
            confirmationTarget = nil
            quickSettingsModel.set(\.confirmation, nil)
        }
    }

    /// A read-back: the phone's state replaces the tiles, and each pending change ends once the
    /// phone reports it (or after `pendingLifetime`, when the phone's answer wins).
    private func applySystemState(_ state: PhoneSystemState?, ticket: UInt64) {
        // R-40: the poll and the read-back share one ordering; an older answer is dropped.
        guard systemReads.accept(ticket) else { return }
        let m = quickSettingsModel
        guard let state else {
            m.set(\.systemLoaded, true)
            return
        }
        let now = Date()
        var pending = m.pendingToggles
        for (toggle, wanted) in pending {
            let expired = pendingSince[toggle].map { now.timeIntervalSince($0) > Self.pendingLifetime } ?? true
            if state[toggle] == wanted || expired {
                pending[toggle] = nil
                pendingSince[toggle] = nil
            }
        }
        if let wanted = m.pendingRinger {
            let expired = ringerPendingSince.map { now.timeIntervalSince($0) > Self.pendingLifetime } ?? true
            if state.ringer == wanted || expired {
                m.set(\.pendingRinger, nil)
                ringerPendingSince = nil
            }
        }
        m.set(\.system, state)
        m.set(\.pendingToggles, pending)
        m.set(\.systemLoaded, true)
    }

    /// Reads the phone again shortly after a change (radios take a moment to switch).
    private func readBackSoon() {
        let pcMode = environment.pcMode
        Task { [weak self] in
            for delay in [700, 2000] {
                try? await Task.sleep(for: .milliseconds(delay))
                guard let self, self.systemPoll != nil else { return }
                let ticket = self.systemReads.begin()
                self.applySystemState(await pcMode.systemState(), ticket: ticket)
            }
        }
    }

    private func send(_ toggle: PhoneSystemToggle, on: Bool) {
        let m = quickSettingsModel
        var pending = m.pendingToggles
        pending[toggle] = on
        m.set(\.pendingToggles, pending)
        pendingSince[toggle] = Date()
        let pcMode = environment.pcMode
        Task { [weak self] in
            do {
                try await pcMode.setSystemToggle(toggle, on: on)
            } catch {
                guard let self else { return }
                var pending = m.pendingToggles
                pending[toggle] = nil
                m.set(\.pendingToggles, pending)
                self.pendingSince[toggle] = nil
                self.showMessage("\(toggle.title) did not change: \(error.localizedDescription)")
            }
            self?.readBackSoon()
        }
    }

    /// How the PC Mode session reaches the phone: `USB`, or `Wi-Fi` through the encrypted bridge.
    private func sessionRouteName() -> String? {
        if let serial = environment.pcMode.sessionSerial {
            return WirelessScrcpy.isBridgeSerial(serial) ? "Wi-Fi" : "USB"
        }
        switch environment.streamRoute {
        case .usbScrcpy: return "USB"
        case .bridgeScrcpy: return "Wi-Fi"
        default: return nil
        }
    }

    private func loadVolume() {
        let pcMode = environment.pcMode
        Task { [weak self] in
            let volume = await pcMode.volumeLevel()
            guard let self, let volume, self.pendingVolumeSteps == 0 else { return }
            self.quickSettingsModel.set(\.volume, volume)
        }
    }

    private func showMessage(_ text: String) {
        quickSettingsModel.set(\.message, text)
        messageTask?.cancel()
        messageTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(3))
            guard !Task.isCancelled, let self, self.quickSettingsModel.message == text else { return }
            self.quickSettingsModel.set(\.message, nil)
        }
    }

    private func reportMountFailure() {
        guard mountRequested else { return }
        switch environment.mounts.state {
        case .mounting, .unmounting:
            break
        case .failed(let message):
            mountRequested = false
            showMessage(message)
        case .mounted, .unmounted:
            mountRequested = false
        }
    }

    // MARK: QuickSettingsActions

    func openConduitSettings() {
        taskbar.dismissPopoversKeepingFocus()
        taskbar.onOpenSettings?()
    }

    func showShortcutList() {
        taskbar.showShortcutList()
    }

    func stopPcMode() {
        taskbar.dismissPopoversKeepingFocus()
        environment.pcMode.stop()
    }

    func mediaPrevious() {
        environment.telemetry.prev()
    }

    func mediaPlayPause() {
        if var track = quickSettingsModel.nowPlaying {
            track.isPlaying.toggle()
            quickSettingsModel.set(\.nowPlaying, track)
        }
        environment.telemetry.togglePlayPause()
    }

    func mediaNext() {
        environment.telemetry.next()
    }

    func takeScreenshot() {
        let m = quickSettingsModel
        guard m.screenshot != .capturing else { return }
        screenshotResetTask?.cancel()
        m.set(\.screenshot, .capturing)
        let pcMode = environment.pcMode
        let clipboard = environment.clipboard
        Task { [weak self] in
            let error = await pcMode.copyScreenshot(to: clipboard)
            guard let self else { return }
            if let error {
                m.set(\.screenshot, .idle)
                self.showMessage(error)
                return
            }
            m.set(\.screenshot, .copied)
            self.showMessage("Screenshot copied")
            self.screenshotResetTask = Task { [weak self] in
                try? await Task.sleep(for: .milliseconds(1600))
                guard !Task.isCancelled, let self, self.quickSettingsModel.screenshot == .copied else { return }
                self.quickSettingsModel.set(\.screenshot, .idle)
            }
        }
    }

    func toggleClipboardSync() {
        let on = !quickSettingsModel.clipboardSync
        quickSettingsModel.set(\.clipboardSync, on)
        environment.clipboard.autoSyncEnabled = on
    }

    func toggleMount() {
        let mounts = environment.mounts
        switch quickSettingsModel.mount {
        case .mounted:
            quickSettingsModel.set(\.mount, .busy)
            mountRequested = true
            mounts.unmount()
        case .unmounted:
            quickSettingsModel.set(\.mount, .busy)
            mountRequested = true
            mounts.mount()
        case .busy, .unavailable:
            break
        }
        taskbar.refresh()
    }

    func toggleScreenOff() {
        let on = !quickSettingsModel.screenOff
        quickSettingsModel.set(\.screenOff, on)
        environment.pcMode.setScreenOff(on) { [weak self] error in
            if let error { self?.showMessage(error) }
            self?.taskbar.refresh()
        }
    }

    /// The PC Mode Screen Off shortcut: the tile's action, from PC Mode's own state (Quick Settings
    /// may be closed). `completion` gets nil or an error, and whether the screen is off now.
    func toggleScreenOff(completion: @escaping (String?, Bool) -> Void) {
        let on = !environment.pcMode.isScreenOff
        quickSettingsModel.set(\.screenOff, on)
        environment.pcMode.setScreenOff(on) { [weak self] error in
            self?.taskbar.refresh()
            completion(error, error == nil ? on : !on)
        }
    }

    func toggleAutoTile() {
        let on = !quickSettingsModel.autoTile
        quickSettingsModel.set(\.autoTile, on)
        tiling.autoTile = on
    }

    func toggleFloatingAlerts() {
        let on = !quickSettingsModel.floatingAlerts
        quickSettingsModel.set(\.floatingAlerts, on)
        environment.notifications.floatingAlertsEnabled = on
    }

    /// Flips a phone control. Turning Wi-Fi off or airplane mode on while PC Mode runs over the
    /// Wi-Fi bridge would end the session, so that waits for the confirmation card. On the phone's
    /// own Mobile Hotspot, turning Wi-Fi on asks too (it can stop the hotspot).
    func toggleSystem(_ toggle: PhoneSystemToggle) {
        let m = quickSettingsModel
        guard let current = m.displayed(toggle) else { return }
        let on = !current
        let hotspot = environment.isPhoneHotspotLink
        if toggle.needsLinkConfirmation(turningOn: on, phoneHotspot: hotspot, wirelessSession: isWirelessSession()) {
            confirmationTarget = (toggle, on)
            let card: QuickSettingsConfirmation = toggle == .airplane ? .airplaneOn : (on ? .wifiOnHotspot : .wifiOff)
            m.set(\.confirmation, card)
            return
        }
        send(toggle, on: on)
    }

    func confirmPendingChange() {
        guard let target = confirmationTarget else { return }
        confirmationTarget = nil
        quickSettingsModel.set(\.confirmation, nil)
        send(target.toggle, on: target.on)
    }

    func cancelPendingChange() {
        confirmationTarget = nil
        quickSettingsModel.set(\.confirmation, nil)
    }

    /// Ring -> Vibrate -> Mute -> Ring (`cmd audio set-ringer-mode`).
    func cycleRinger() {
        let m = quickSettingsModel
        guard let current = m.displayedRinger else { return }
        let next = current.next
        m.set(\.pendingRinger, next)
        ringerPendingSince = Date()
        let pcMode = environment.pcMode
        Task { [weak self] in
            do {
                try await pcMode.setRinger(next)
            } catch {
                guard let self else { return }
                if m.pendingRinger == next {
                    m.set(\.pendingRinger, nil)
                    self.ringerPendingSince = nil
                }
                self.showMessage("The ringer did not change: \(error.localizedDescription)")
            }
            self?.readBackSoon()
        }
    }

    /// Opens the phone's QR scanner (Google Lens, else a camera app) as a PC Mode window.
    func openQrScanner() {
        guard let package = QrScannerApps.pick(installed: Set(environment.appCatalog.apps.map(\.package))) else {
            showMessage("No QR scanner or camera app found on the phone")
            return
        }
        taskbar.dismissPopoversKeepingFocus()
        taskbar.launchFromDrawer(package)
    }

    /// The session (or the stream route PC Mode would use) runs over the encrypted Wi-Fi bridge.
    private func isWirelessSession() -> Bool {
        if environment.pcMode.isWirelessSession { return true }
        if case .bridgeScrcpy = environment.streamRoute { return true }
        return false
    }

    /// `input keyevent 24` / `25`. The bar moves at once; the phone's reading after the last queued
    /// key replaces it.
    func stepVolume(up: Bool) {
        let m = quickSettingsModel
        if let volume = m.volume { m.set(\.volume, PcModeTrayText.stepped(volume, up: up)) }
        pendingVolumeSteps += 1
        let pcMode = environment.pcMode
        let display = pcMode.displayId
        volumeQueue.enqueue({ [weak self] in
            guard !Task.isCancelled, display != nil, pcMode.displayId == display else {
                self?.pendingVolumeSteps = max(0, (self?.pendingVolumeSteps ?? 1) - 1)
                return
            }
            var level: MediaVolume?
            var failure: String?
            do {
                level = try await pcMode.stepVolume(up: up)
            } catch {
                failure = "Volume did not reach the phone: \(error.localizedDescription)"
            }
            guard let self else { return }
            self.pendingVolumeSteps = max(0, self.pendingVolumeSteps - 1)
            if self.pendingVolumeSteps == 0, let level { m.set(\.volume, level) }
            if let failure { self.showMessage(failure) }
        }, onDrop: { [weak self] in self?.pendingVolumeSteps = max(0, (self?.pendingVolumeSteps ?? 1) - 1) })
    }

    /// The level of the volume shortcuts (`PcModeLevelController`), in one queue with the − / + keys so
    /// neither overtakes the other. Of several waiting levels only the newest is sent. `done` gets what
    /// the phone has then, or why it did not work.
    func setVolume(to level: Int, done: @escaping (MediaVolume?, String?) -> Void) {
        let m = quickSettingsModel
        if let v = m.volume { m.set(\.volume, MediaVolume(level: level, min: v.min, max: v.max)) }
        let isWaiting = wantedVolume != nil
        wantedVolume = level
        guard !isWaiting else { return }
        pendingVolumeSteps += 1
        let pcMode = environment.pcMode
        let display = pcMode.displayId
        volumeQueue.enqueue({ [weak self] in
            guard let self else { return }
            defer { self.pendingVolumeSteps = max(0, self.pendingVolumeSteps - 1) }
            guard !Task.isCancelled, display != nil, pcMode.displayId == display, let level = self.wantedVolume else { return }
            self.wantedVolume = nil
            do {
                let answer = try await pcMode.setVolume(to: level)
                guard !Task.isCancelled else { return }
                if self.pendingVolumeSteps == 1, let answer { m.set(\.volume, answer) }
                done(answer, nil)
            } catch {
                if !Task.isCancelled { done(nil, "Volume did not reach the phone: \(error.localizedDescription)") }
            }
        }, onDrop: { [weak self] in
            self?.wantedVolume = nil
            self?.pendingVolumeSteps = max(0, (self?.pendingVolumeSteps ?? 1) - 1)
        })
    }
}
