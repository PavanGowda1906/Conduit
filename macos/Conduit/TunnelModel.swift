import Combine
import ConduitHelpers
import Foundation
import os

/// The latency figure alone, observed only by the views that print it (HANDOFF Task 11): a new
/// ping every 15 s re-renders those labels, not the whole app and not the status menu.
@MainActor
final class LatencyModel: ObservableObject {
    @Published private(set) var pingMillis: UInt64?

    func set(_ ms: UInt64?) {
        if pingMillis != ms { pingMillis = ms }
    }
}

/// Bridges the Rust tunnel into main-actor UI state. No blocking calls happen here:
/// `connect`/`disconnect` only enqueue commands and `sendPing` is async.
@MainActor
final class TunnelModel {
    static let companionPort: UInt16 = 27777

    private(set) var state: ConnState = .disconnected
    private(set) var activeRoute: ActiveRoute = .disconnected
    private(set) var transportMode: TransportMode = TunnelModel.loadSavedTransportMode()
    private(set) var lastError: String?
    /// Round-trip latency, published on its own (`latency`), never through `onChange`.
    let latency = LatencyModel()
    var lastPingMillis: UInt64? { latency.pingMillis }
    /// True while the paired phone is on USB (authorized, companion installed, stable 1.5 s),
    /// pushed by the Rust `adb track-devices` watcher: no polling.
    private(set) var usbAdbAttached = false
    /// Counts phone sessions; it changes without leaving `.active` when Auto mode moves a
    /// Wi-Fi session onto USB. Per-session phone state must be set up again when it does.
    private(set) var sessionEpoch: UInt64 = 0
    /// Why the last connection attempt failed; nil while connected.
    private(set) var connectionProblem: ConnectionProblem?
    /// Mac interface carrying the current LAN route (`en0`, `utun4`, ...).
    private(set) var routeInterface: String?
    /// Set by `LanDiscoveryController` when Bonjour browsing hits a Local Network policy denial.
    var localNetworkDenied: () -> Bool = { false }
    /// LAN addresses the tunnel will dial, in order.
    var lanEndpointHosts: [String] { pendingEndpoints.map(\.host) }
    var onChange: (() -> Void)?
    /// Called once, when the Rust client is first created.
    var onClientCreated: ((ConduitClient) -> Void)?
    /// Called after `resetClient()` shut the Rust client down and dropped it: every store handed
    /// the client in `onClientCreated` must let go of it here (R-01).
    var onClientDestroyed: (() -> Void)?
    /// Called whenever a Wi-Fi route connects so the peer's IP can be persisted cleanly off main actor.
    var onLanRouteConnected: ((String) -> Void)?

    private var client: ConduitClient?
    private var subscription: StateSubscription?
    private var routeSubscription: RouteSubscription?
    private var pendingEndpoints: [LanEndpoint] = []
    private var autoConnectTask: Task<Void, Never>?
    private var latencyTask: Task<Void, Never>?
    private var usbSubscription: StateSubscription?

    private final class Bridge: StateListener, @unchecked Sendable {
        let forward: @Sendable (ConnState) -> Void
        init(_ forward: @escaping @Sendable (ConnState) -> Void) { self.forward = forward }
        func onState(state: ConnState) { forward(state) }
    }

    private final class UsbBridge: UsbPresenceListener, @unchecked Sendable {
        let forward: @Sendable (UsbPhonePresence) -> Void
        init(_ forward: @escaping @Sendable (UsbPhonePresence) -> Void) { self.forward = forward }
        func onUsbPresence(presence: UsbPhonePresence) { forward(presence) }
    }

    private final class RouteBridge: RouteListener, @unchecked Sendable {
        let forward: @Sendable (ActiveRoute) -> Void
        init(_ forward: @escaping @Sendable (ActiveRoute) -> Void) { self.forward = forward }
        func onRoute(route: ActiveRoute) { forward(route) }
    }

    /// The phone's model and API level, read across the FFI only when the state or route
    /// changes, never on render (R-05).
    private(set) var deviceModel: String?
    private(set) var peerDescription: String?

    var isWifiRoute: Bool {
        if case .wifi = activeRoute { return true }
        return false
    }

    /// scrcpy-backed features (Mirror, PC Mode, Phone Camera) need an ADB device on USB.
    /// They are blocked only when the tunnel runs over Wi-Fi and no USB device is attached.
    /// What actually carries a LAN route: Wi-Fi, the phone's USB tethering, or Ethernet. Stored
    /// when the route or the Mac's network changes (R-05); no system call per render.
    private(set) var routeMedium: LanEndpointHelpers.RouteMedium = .wifi

    /// Short route name for pills: `USB`, `Wi-Fi`, `USB tether`, `Ethernet`.
    var routeShortName: String {
        switch activeRoute {
        case .usb: return "USB"
        case .wifi: return routeMedium.label
        case .disconnected: return "Offline"
        }
    }

    var routeIconName: String {
        switch activeRoute {
        case .usb: return "usb"
        case .wifi: return routeMedium == .wifi ? "wifi" : (routeMedium == .usbTether ? "usb" : "lan")
        case .disconnected: return "link_off"
        }
    }

    var usbStreamingBlocked: Bool { isWifiRoute && !usbAdbAttached }

    /// Live route badge, e.g. `USB · 2 ms` or `Wi-Fi · 4 ms`; nil when not connected.
    var routeBadge: String? {
        guard state == .active else { return nil }
        let name: String
        switch activeRoute {
        case .usb: name = "USB"
        case .wifi: name = routeMedium.label
        case .disconnected: return nil
        }
        guard let ms = lastPingMillis else { return name }
        return "\(name) · \(ms) ms"
    }

    func connect() {
        autoConnectTask?.cancel()
        autoConnectTask = nil
        guard client != nil || SessionSecretStore.cachedSessionKey != nil else {
            // Task 13: the first Keychain read runs off the main actor; later connects use the
            // in-memory key.
            guard secretLoadTask == nil else { return }
            secretLoadTask = Task { [weak self] in
                let loaded: Result<Data, Error> = await Task.detached(priority: .userInitiated) {
                    Result { try SessionSecretStore.load() }
                }.value
                // Unpair / re-pair (resetClient) cancelled it: never connect with that key.
                guard let self, !Task.isCancelled else { return }
                self.secretLoadTask = nil
                switch loaded {
                case .success(let secret): self.connect(secret: secret)
                case .failure(let error):
                    self.lastError = error.localizedDescription
                    self.onChange?()
                }
            }
            return
        }
        connect(secret: SessionSecretStore.cachedSessionKey)
    }

    private var secretLoadTask: Task<Void, Never>?

    private func connect(secret cached: Data?) {
        do {
            if client == nil {
                guard let secret = cached else { throw SessionSecretStore.StoreError.missing(SessionSecretStore.fileURL) }
                let adb = Self.locateADB()
                let c = try ConduitClient(secret: secret, port: Self.companionPort, adbPath: adb, adbSerial: nil)
                c.setTransportMode(mode: transportMode)
                c.setRouteHold(hold: routeHold)
                if !pendingEndpoints.isEmpty {
                    try? c.setLanEndpoints(endpoints: pendingEndpoints)
                }
                client = c
                onClientCreated?(c)
                subscription = c.subscribeState(listener: Bridge { [weak self] state in
                    Task { @MainActor in self?.apply(state) }
                })
                routeSubscription = c.subscribeRoute(listener: RouteBridge { [weak self] route in
                    Task { @MainActor in self?.applyRoute(route) }
                })
                usbSubscription = c.subscribeUsbPresence(listener: UsbBridge { [weak self] presence in
                    Task { @MainActor in self?.applyUsbPresence(presence) }
                })
            }
            lastError = nil
            client?.connect()
        } catch {
            lastError = error.localizedDescription
            onChange?()
        }
    }

    func setLanEndpoints(_ endpoints: [LanEndpoint]) {
        guard endpoints != pendingEndpoints else { return }
        pendingEndpoints = endpoints
        updateLanDialBlocked()
        try? client?.setLanEndpoints(endpoints: endpoints)
    }

    func setTransportMode(_ mode: TransportMode) {
        guard mode != transportMode else { return }
        transportMode = mode
        Self.saveTransportMode(mode)
        client?.setTransportMode(mode: mode)
        onChange?()
    }

    /// Kills the adb USB watcher; call from `applicationWillTerminate`.
    func stopUsbWatch() {
        client?.stopUsbWatch()
    }

    /// See `ConduitClient.setRouteHold`. Cheap; called on every store change.
    func setRouteHold(_ hold: Bool) {
        guard hold != routeHold else { return }
        routeHold = hold
        client?.setRouteHold(hold: hold)
    }

    private var routeHold = false

    func disconnect() {
        autoConnectTask?.cancel()
        autoConnectTask = nil
        client?.disconnect()
    }

    func resetClient() {
        autoConnectTask?.cancel()
        autoConnectTask = nil
        stopLatencyProbe()
        subscription?.cancel()
        subscription = nil
        routeSubscription?.cancel()
        routeSubscription = nil
        usbSubscription?.cancel()
        usbSubscription = nil
        // Releases the runtime's work, the adb watcher, WebDAV and the bridge now, instead of
        // whenever the last store drops its reference (R-01).
        let hadClient = client != nil
        client?.shutdown()
        client = nil
        if hadClient { onClientDestroyed?() }
        secretLoadTask?.cancel()
        secretLoadTask = nil
        state = .disconnected
        activeRoute = .disconnected
        latency.set(nil)
        deviceModel = nil
        peerDescription = nil
        lastError = nil
        onChange?()
    }

    /// Rebuilds the client with the freshly stored session key and connects automatically.
    ///
    /// When pairing reported the phone's LAN address, it is pushed to the Rust client as the
    /// first LAN endpoint before mDNS resolves, so the tunnel dials `lanHost:27777` directly.
    /// The grace period gives `CompanionService` time to rebind its LAN listener after it
    /// persists the new credentials.
    func connectAfterPairing(lanHost: String?, grace: Duration = .milliseconds(300)) {
        resetClient()
        if let host = lanHost?.trimmingCharacters(in: .whitespacesAndNewlines),
           LanEndpointHelpers.isAllowedPeerHost(host, allowLoopback: false)
        {
            let direct = LanEndpoint(host: host, port: Self.companionPort)
            pendingEndpoints = [direct] + pendingEndpoints.filter { $0 != direct }
        }
        autoConnectTask = Task { [weak self] in
            try? await Task.sleep(for: grace)
            guard !Task.isCancelled, let self else { return }
            self.autoConnectTask = nil
            self.connect()
        }
    }

    func reconnectAfterPairing() {
        connectAfterPairing(lanHost: nil, grace: .zero)
    }

    func ping() {
        guard let client else { return }
        Task { [weak self] in
            do {
                let ms = try await client.sendPing()
                self?.pingFinished(ms: ms, error: nil)
            } catch {
                self?.pingFinished(ms: nil, error: error.localizedDescription)
            }
        }
    }

    private func pingFinished(ms: UInt64?, error: String?) {
        latency.set(ms)
        // Only an error changes app-wide state; the figure itself is the latency model's.
        if let error {
            lastError = error
            onChange?()
        }
    }

    private static let log = Logger(subsystem: "com.conduit.mac", category: "tunnel")

    private func apply(_ newState: ConnState) {
        if newState != state {
            Self.log.info("state: \(String(describing: newState), privacy: .public)")
        }
        state = newState
        if newState != .active {
            activeRoute = .disconnected
            latency.set(nil)
        }
        readSessionEpoch()
        refreshPeerInfo()
        updateConnectionProblem()
        updateLatencyProbe()
        onChange?()
    }

    private func applyRoute(_ newRoute: ActiveRoute) {
        if newRoute != activeRoute {
            // Route kind only: never the phone's address.
            let kind: String
            switch newRoute {
            case .usb: kind = "usb"
            case .wifi: kind = "wifi"
            case .disconnected: kind = "none"
            }
            Self.log.info("route: \(kind, privacy: .public)")
        }
        readSessionEpoch()
        activeRoute = newRoute
        if case .wifi(let host, _) = newRoute {
            routeInterface = LanHostInspector.interface(reaching: host)
        } else {
            routeInterface = nil
        }
        updateRouteMedium()
        refreshPeerInfo()
        if case .wifi(let host, _) = newRoute {
            onLanRouteConnected?(host)
        }
        updateLatencyProbe()
        onChange?()
    }

    private func readSessionEpoch() {
        if let epoch = client?.sessionEpoch() { sessionEpoch = epoch }
    }

    /// One FFI read per state or route event (they arrive in either order), not per render.
    private func refreshPeerInfo() {
        let info = client?.peerInfo()
        deviceModel = info?.deviceModel
        peerDescription = info.map { "\($0.deviceModel) (Android API \($0.sdkInt))" }
    }

    private func updateRouteMedium() {
        routeMedium = LanEndpointHelpers.routeMedium(interface: routeInterface,
                                                     wifiInterfaceNames: LanHostInspector.cachedWifiInterfaceNames())
    }

    /// The Mac's network changed (the path monitor fired): re-derive what carries the route and
    /// whether a Local Network denial still applies. Called on the main actor.
    func networkPathChanged() {
        LanHostInspector.invalidateWifiInterfaceNames()
        if case .wifi(let host, _) = activeRoute {
            routeInterface = LanHostInspector.interface(reaching: host)
        }
        let medium = routeMedium
        updateRouteMedium()
        let blocked = lanDialBlocked
        updateLanDialBlocked()
        if medium != routeMedium || blocked != lanDialBlocked { onChange?() }
    }

    /// Reads the transport's last failure so "Reconnecting…" can say why. Contains no secrets.
    private func updateConnectionProblem() {
        let problem: ConnectionProblem? = state == .active ? nil : client?.connectionProblem()
        guard problem != connectionProblem else { return }
        connectionProblem = problem
        updateLanDialBlocked()
        if let problem {
            Self.log.notice("connection problem: \(String(describing: problem), privacy: .public)")
            lastError = describeCurrent(problem)
        } else if state == .active {
            lastError = nil
        }
    }

    /// `EHOSTUNREACH` means "blocked by Local Network privacy" only when the address is on a
    /// network the Mac is actually connected to; a saved address from another network is just gone.
    private func describeCurrent(_ p: ConnectionProblem) -> String {
        guard p == .localNetworkBlocked else { return Self.describe(p, mode: transportMode) }
        if localNetworkBlocked {
            return Self.describe(.localNetworkBlocked, mode: transportMode)
                + " This copy of Conduit is at \(Bundle.main.bundleURL.path)."
        }
        let hosts = lanEndpointHosts
        let list = hosts.isEmpty ? "none" : hosts.joined(separator: ", ")
        return "Your phone's saved address (\(list)) isn't on the network this Mac is using. Join the phone's hotspot or Wi-Fi, or Pair via QR again."
    }

    /// macOS Local Network privacy is refusing the phone: the dial failed with `EHOSTUNREACH`
    /// (or `ENETUNREACH` / `EPERM`) to an address on a network this Mac is connected to, or
    /// Bonjour reported a policy denial. Drives the "Local Network access denied" banners, so a
    /// blocked app explains itself instead of sitting on "Connecting…".
    var localNetworkBlocked: Bool {
        localNetworkDenied() || lanDialBlocked
    }

    /// The dial half of `localNetworkBlocked`, stored where its inputs change (R-05): it walks
    /// `getifaddrs` once per saved endpoint, so it must not run per render.
    private var lanDialBlocked = false

    private func updateLanDialBlocked() {
        lanDialBlocked = connectionProblem == .localNetworkBlocked
            && lanEndpointHosts.contains { LanHostInspector.interface(reaching: $0) != nil }
    }

    static func describe(_ p: ConnectionProblem, mode: TransportMode) -> String {
        switch p {
        case .localNetworkBlocked:
            return "macOS is blocking Conduit from your local network. Allow Conduit in System Settings › Privacy & Security › Local Network."
        case .noLanAddress:
            return "No Wi-Fi address for your phone yet. Pair via QR on the same Wi-Fi or hotspot."
        case .phoneUnreachable:
            return "Your phone isn't answering on Wi-Fi. Check both are on the same network and Conduit is running on the phone."
        case .connectionRefused:
            return "Your phone refused the connection. Open Conduit on the phone and turn on Encrypted Wi-Fi."
        case .authRejected:
            return "Your phone rejected this Mac's key. Pair again via QR."
        case .pausedOnPhone:
            return "You disconnected this Mac on the phone. Tap Reconnect in Conduit on the phone and it reconnects by itself."
        case .turnedOffOnPhone:
            return "Conduit is turned off on the phone. Turn it on in the Conduit app on the phone and it reconnects by itself."
        case .usbUnavailable:
            return mode == .usbOnly
                ? "No phone on USB. Plug it in, or switch Connection Mode to Auto."
                : "Phone isn't on USB and no Wi-Fi address is known yet. Plug in USB or pair via QR."
        case .other(let message):
            return message
        }
    }

    // MARK: Latency badge

    private static let latencyInterval: Duration = .seconds(15)

    /// Measures round-trip latency right after a route comes up and then every 15 s. Failures
    /// are not surfaced: the tunnel's own keepalive reports real disconnects.
    /// Route and state callbacks arrive as separate main-actor hops in either order, so the
    /// probe runs only once both report a live tunnel.
    private func updateLatencyProbe() {
        guard state == .active, activeRoute != .disconnected, let client else {
            stopLatencyProbe()
            return
        }
        guard latencyTask == nil else { return }
        latencyTask = Task { [weak self] in
            while !Task.isCancelled {
                let ms = try? await client.sendPing()
                guard !Task.isCancelled, let self else { return }
                // Task 11: only the latency labels re-render; no app-wide store change.
                if let ms { self.latency.set(ms) }
                // `sys.hello` is answered before this ping (same ordered channel): fill in the
                // phone's model if Active was published before the hello reply.
                if self.deviceModel == nil {
                    self.refreshPeerInfo()
                    if self.deviceModel != nil { self.onChange?() }
                }
                try? await Task.sleep(for: Self.latencyInterval)
            }
        }
    }

    private func stopLatencyProbe() {
        latencyTask?.cancel()
        latencyTask = nil
    }

    // MARK: USB presence

    private func applyUsbPresence(_ presence: UsbPhonePresence) {
        // Unknown means adb is restarting: keep the last answer so USB features (Mirror, PC
        // Mode) are not switched off for those seconds.
        guard presence.state != .unknown else { return }
        AdbTarget.shared.serial = presence.serial
        let attached = presence.state == .present
        guard attached != usbAdbAttached else { return }
        usbAdbAttached = attached
        Self.log.info("usb phone: \(attached ? "attached" : "detached", privacy: .public)")
        // Plugging the cable in connects a paired Mac that sits disconnected, even after a
        // manual Disconnect: the cable is the user asking for it. While reconnecting, the
        // tunnel itself retries at once.
        if attached, state == .disconnected, client != nil {
            client?.connect()
        }
        onChange?()
    }

    // MARK: Transport mode persistence

    private static let modePrefKey = "conduit.transportMode"

    private static func loadSavedTransportMode() -> TransportMode {
        switch UserDefaults.standard.string(forKey: modePrefKey) {
        case "usbOnly": return .usbOnly
        case "wifiOnly": return .wifiOnly
        default: return .auto
        }
    }

    private static func saveTransportMode(_ mode: TransportMode) {
        let raw: String
        switch mode {
        case .auto: raw = "auto"
        case .usbOnly: raw = "usbOnly"
        case .wifiOnly: raw = "wifiOnly"
        }
        UserDefaults.standard.set(raw, forKey: modePrefKey)
    }

    nonisolated static func locateADB() -> String? {
        let candidates = ["/opt/homebrew/bin/adb", "/usr/local/bin/adb",
                          NSHomeDirectory() + "/Library/Android/sdk/platform-tools/adb"]
        return candidates.first { FileManager.default.isExecutableFile(atPath: $0) }
    }
}
