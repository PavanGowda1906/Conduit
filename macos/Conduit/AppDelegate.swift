import AppKit

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    private let model = TunnelModel()
    private let notifications = NotificationStore()
    private var statusItem: NSStatusItem?
    private let stateItem = NSMenuItem(title: "Disconnected", action: nil, keyEquivalent: "")
    private let detailItem = NSMenuItem(title: "", action: nil, keyEquivalent: "")
    private let notifStatusItem = NSMenuItem(title: "", action: nil, keyEquivalent: "")
    private lazy var floatingAlertsItem = makeItem("Floating Alerts", #selector(toggleFloatingAlerts))
    private lazy var hideSensitiveItem = makeItem("Hide Sensitive Apps", #selector(toggleHideSensitive))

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
        menu.addItem(makeItem("Quit Conduit", #selector(quit), key: "q"))
        item.menu = menu
        statusItem = item
        model.onChange = { [weak self] in self?.refresh() }
        model.onClientCreated = { [weak self] client in self?.notifications.attach(client) }
        notifications.onChange = { [weak self] in self?.refresh() }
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
    @objc private func quit() { NSApp.terminate(nil) }
}
