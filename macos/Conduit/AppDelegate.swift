import AppKit

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate, NSMenuItemValidation {
    private let model = TunnelModel()
    private let notifications = NotificationStore()
    private let mounts = MountManager()
    private let telemetry = TelemetryStore()
    private let clipboard = ClipboardController()
    private var statusItem: NSStatusItem?
    private let stateItem = NSMenuItem(title: "Disconnected", action: nil, keyEquivalent: "")
    private let detailItem = NSMenuItem(title: "", action: nil, keyEquivalent: "")
    private let notifStatusItem = NSMenuItem(title: "", action: nil, keyEquivalent: "")
    private lazy var floatingAlertsItem = makeItem("Floating Alerts", #selector(toggleFloatingAlerts))
    private lazy var hideSensitiveItem = makeItem("Hide Sensitive Apps", #selector(toggleHideSensitive))
    // Temporary Slice 3 entries until the Workspace window exists.
    private lazy var mountItem = makeItem("Mount Phone in Finder", #selector(toggleMount))
    private lazy var openDriveItem = makeItem("Open Mounted Drive", #selector(openDrive))
    private let mountStatusItem = NSMenuItem(title: "", action: nil, keyEquivalent: "")
    // Temporary Slice 4 entries until the Workspace window exists.
    private let batteryItem = NSMenuItem(title: "Phone battery: —", action: nil, keyEquivalent: "")
    private let nowPlayingItem = NSMenuItem(title: "Now Playing: nothing", action: nil, keyEquivalent: "")
    private lazy var playPauseItem = makeItem("Play", #selector(playPause))
    private lazy var nextTrackItem = makeItem("Next Track", #selector(nextTrack))
    private lazy var pushClipItem = makeItem("Push Clipboard to Phone", #selector(pushClipboard))
    private lazy var pullClipItem = makeItem("Pull Clipboard from Phone", #selector(pullClipboard))
    private lazy var autoSyncItem = makeItem("Auto-Sync Clipboard (Mac → Phone)", #selector(toggleAutoSync))
    private let clipStatusItem = NSMenuItem(title: "", action: nil, keyEquivalent: "")
    private lazy var ringItem = makeItem("Ring Phone", #selector(toggleRing))

    func applicationDidFinishLaunching(_ notification: Notification) {
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        item.button?.title = "Conduit"
        let menu = NSMenu()
        menu.addItem(stateItem)
        detailItem.isHidden = true
        menu.addItem(detailItem)
        menu.addItem(.separator())
        menu.addItem(makeItem("Connect", #selector(connect)))
        menu.addItem(makeItem("Disconnect", #selector(disconnect)))
        menu.addItem(makeItem("Send Ping", #selector(ping)))
        menu.addItem(.separator())
        menu.addItem(notifStatusItem)
        menu.addItem(floatingAlertsItem)
        hideSensitiveItem.toolTip = "Hide content from banking, wallet, authenticator and password-manager apps. "
            + "Notifications the phone marks as secret are always hidden."
        menu.addItem(hideSensitiveItem)
        menu.addItem(makeItem("Test Alert", #selector(testAlert)))
        menu.addItem(.separator())
        menu.addItem(mountItem)
        menu.addItem(openDriveItem)
        mountStatusItem.isHidden = true
        menu.addItem(mountStatusItem)
        menu.addItem(.separator())
        menu.addItem(batteryItem)
        menu.addItem(nowPlayingItem)
        menu.addItem(playPauseItem)
        menu.addItem(nextTrackItem)
        menu.addItem(ringItem)
        menu.addItem(.separator())
        menu.addItem(pushClipItem)
        menu.addItem(pullClipItem)
        autoSyncItem.toolTip = "Sends what you copy on the Mac to the phone. Passwords and one-time codes "
            + "marked concealed by their app are never sent. Android only lets Conduit read the phone "
            + "clipboard while its app is open, so phone to Mac stays manual."
        menu.addItem(autoSyncItem)
        clipStatusItem.isHidden = true
        menu.addItem(clipStatusItem)
        menu.addItem(.separator())
        menu.addItem(makeItem("Quit Conduit", #selector(quit), key: "q"))
        item.menu = menu
        statusItem = item
        model.onChange = { [weak self] in
            guard let self else { return }
            self.mounts.tunnelStateChanged(self.model.state)
            self.clipboard.connectionChanged(active: self.model.state == .active)
            self.refresh()
        }
        model.onClientCreated = { [weak self] client in
            self?.notifications.attach(client)
            self?.mounts.attach(client)
            self?.telemetry.attach(client)
            self?.clipboard.attach(client)
        }
        telemetry.onChange = { [weak self] in self?.refresh() }
        clipboard.onChange = { [weak self] in self?.refresh() }
        notifications.onChange = { [weak self] in self?.refresh() }
        mounts.onChange = { [weak self] in self?.refresh() }
        mounts.deviceName = { [weak self] in self?.model.deviceModel }
        refresh()
    }

    private func makeItem(_ title: String, _ action: Selector, key: String = "") -> NSMenuItem {
        let item = NSMenuItem(title: title, action: action, keyEquivalent: key)
        item.target = self
        return item
    }

    private func refresh() {
        stateItem.title = "Status: \(Self.label(model.state))"
        var details: [String] = []
        if let peer = model.peerDescription { details.append(peer) }
        if let ms = model.lastPingMillis { details.append("Ping \(ms) ms") }
        if let err = model.lastError { details.append(err) }
        detailItem.title = details.joined(separator: " · ")
        detailItem.isHidden = details.isEmpty
        statusItem?.button?.title = model.state == .active ? "Conduit ●" : "Conduit"
        notifStatusItem.title = model.state == .active ? notifications.statusLine : "Phone notifications: not connected"
        floatingAlertsItem.state = notifications.floatingAlertsEnabled ? .on : .off
        hideSensitiveItem.state = notifications.hideSensitiveApps ? .on : .off
        let active = model.state == .active
        batteryItem.title = active ? telemetry.batteryLine : "Phone battery: not connected"
        nowPlayingItem.title = active ? telemetry.nowPlayingLine : "Now Playing: not connected"
        playPauseItem.title = telemetry.isPlaying ? "Pause" : "Play"
        ringItem.title = telemetry.isRinging ? "Stop Ringing Phone" : "Ring Phone"
        autoSyncItem.state = clipboard.autoSyncEnabled ? .on : .off
        let clipLine = telemetry.lastError ?? clipboard.statusLine
        clipStatusItem.title = clipLine
        clipStatusItem.isHidden = clipLine.isEmpty
        switch mounts.state {
        case .unmounted, .failed: mountItem.title = "Mount Phone in Finder"
        case .mounting: mountItem.title = "Mounting…"
        case .mounted: mountItem.title = "Eject Phone"
        case .unmounting: mountItem.title = "Ejecting…"
        }
        if case .failed(let message) = mounts.state {
            mountStatusItem.title = message
            mountStatusItem.isHidden = false
        } else {
            mountStatusItem.isHidden = true
        }
    }

    func validateMenuItem(_ item: NSMenuItem) -> Bool {
        switch item.action {
        case #selector(toggleMount): return !mounts.isBusy && (mounts.mountedURL != nil || model.state == .active)
        case #selector(openDrive): return mounts.mountedURL != nil
        case #selector(playPause): return model.state == .active && telemetry.hasMedia
        case #selector(nextTrack): return model.state == .active && telemetry.canNext
        case #selector(toggleRing), #selector(pushClipboard), #selector(pullClipboard): return model.state == .active
        default: return true
        }
    }

    func applicationWillTerminate(_ notification: Notification) {
        mounts.unmountAll()
    }

    private static func label(_ s: ConnState) -> String {
        switch s {
        case .disconnected: return "Disconnected"
        case .ensuringForward: return "Setting up ADB forward…"
        case .startingService: return "Starting phone service…"
        case .connecting: return "Connecting…"
        case .handshaking: return "Authenticating…"
        case .active: return "Connected"
        case .reconnecting: return "Reconnecting…"
        }
    }

    @objc private func connect() { model.connect() }
    @objc private func disconnect() { model.disconnect() }
    @objc private func ping() { model.ping() }
    @objc private func toggleFloatingAlerts() { notifications.floatingAlertsEnabled.toggle() }
    @objc private func toggleHideSensitive() { notifications.hideSensitiveApps.toggle() }
    @objc private func testAlert() { notifications.showTestAlert() }
    @objc private func toggleMount() {
        if mounts.mountedURL != nil { mounts.unmount() } else { mounts.mount() }
    }
    @objc private func openDrive() { mounts.openInFinder() }
    @objc private func playPause() { telemetry.togglePlayPause() }
    @objc private func nextTrack() { telemetry.next() }
    @objc private func toggleRing() { telemetry.toggleRing() }
    @objc private func pushClipboard() { clipboard.pushToPhone() }
    @objc private func pullClipboard() { clipboard.pullFromPhone() }
    @objc private func toggleAutoSync() { clipboard.autoSyncEnabled.toggle() }
    @objc private func quit() { NSApp.terminate(nil) }
}
