import AppKit

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    private let model = TunnelModel()
    private var statusItem: NSStatusItem?
    private let stateItem = NSMenuItem(title: "Disconnected", action: nil, keyEquivalent: "")
    private let detailItem = NSMenuItem(title: "", action: nil, keyEquivalent: "")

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
        menu.addItem(makeItem("Quit Conduit", #selector(quit), key: "q"))
        item.menu = menu
        statusItem = item
        model.onChange = { [weak self] in self?.refresh() }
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
    @objc private func quit() { NSApp.terminate(nil) }
}
