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
    /// Whose phone is on the cable. Any phone with Conduit shows up here, also one that is not
    /// the phone in use; adb only ever addresses `AdbTarget`.
    private(set) var cable: UsbCableState = .unknown
    /// The phone in use authenticated over the cable: this serial is certainly its own.
    var onCableProven: ((String) -> Void)?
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
    /// The paired phone left USB (cable pulled, or adb lost it).
    var onUsbDetached: (() -> Void)?
    /// Typed session transitions (R-02 / R-04), delivered after `onChange` for the same
    /// snapshot: started, replaced (new epoch without leaving Active), ended, and the phone's
    /// `sys.hello` arriving. Stores act on these instead of guessing edges from `onChange`.
    var onSessionEdge: ((SessionEdgeTracker.Edge) -> Void)?
    /// Called once, when the Rust client is first created.
    var onClientCreated: ((ConduitClient) -> Void)?
    /// Called after `resetClient()` shut the Rust client down and dropped it: every store handed
    /// the client in `onClientCreated` must let go of it here (R-01).
    var onClientDestroyed: (() -> Void)?
    /// Called whenever a Wi-Fi route connects so the peer's IP can be persisted cleanly off main actor.
    var onLanRouteConnected: ((String) -> Void)?

    private var client: ConduitClient?
    /// A tunnel client exists (it needs a stored key; it owns the paired phone's USB watcher).
    var hasClient: Bool { client != nil }
    /// The one session subscription (R-02): state, route, epoch, peer and problem together.
    private var sessionSubscription: FfiSubscription?
    private var pendingEndpoints: [LanEndpoint] = []
    private var autoConnectTask: Task<Void, Never>?
    private var latencyTask: Task<Void, Never>?
    private var usbSubscription: FfiSubscription?
    private var sessionEdges = SessionEdgeTracker()

    /// The phone's `sys.hello`, from the session snapshot; nil until it arrives.
    private(set) var peer: PeerInfo?
    /// The phone's model and API level, set from the snapshot, never read on render (R-05).
    private(set) var deviceModel: String?
    private(set) var peerDescription: String?
    /// The Android API level of the phone in use, while it is connected.
    var phoneSdk: Int? { peer.map { Int($0.sdkInt) } }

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
                let rule = SessionSecretStore.roster.usbRule
                let c = try ConduitClient.forPairedPhone(secret: secret, port: Self.companionPort, adbPath: adb,
                                                         policy: UsbPhonePolicy(rule))
                c.setTransportMode(mode: transportMode)
                c.setRouteHold(hold: routeHold)
                c.setCableInterface(index: networkCable.map { if_nametoindex($0.interface) })
                if !pendingEndpoints.isEmpty {
                    try? c.setLanEndpoints(endpoints: pendingEndpoints)
                }
                client = c
                onClientCreated?(c)
                // R-03: one ordered stream per subscription, drained by one main-actor task.
                sessionSubscription = FfiSubscription(
                    FfiStream<SessionSnapshot>(),
                    subscribe: { c.subscribeSession(listener: $0).cancel },
                    handle: { [weak self] snapshot in self?.apply(snapshot) }
                )
                usbSubscription = FfiSubscription(
                    FfiStream<UsbCableInfo>(),
                    subscribe: { c.watchUsbCable(listener: $0).cancel },
                    handle: { [weak self] info in self?.applyCable(UsbCableState(info)) }
                )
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

    /// The network cable Conduit may use (`LanHostInspector.networkCable`); nil leaves the way to macOS.
    private(set) var networkCable: CableChoice.Service?

    /// New connections try `next` first. A live session on another network moves to it as soon as
    /// no window, stream or transfer would be cut; one on a cable that is gone is noticed by
    /// `networkPathChanged`.
    func setNetworkCable(_ next: CableChoice.Service?) {
        guard next != networkCable else { return }
        networkCable = next
        // The name of the interface only, never an address.
        Self.log.info("network cable: \(next?.interface ?? "none", privacy: .public)")
        client?.setCableInterface(index: next.map { if_nametoindex($0.interface) })
        if let next, isWifiRoute, client?.lanLocalAddress() != next.address { redialWhenIdle() }
    }

    func redialWhenIdle() {
        client?.redialWhenIdle()
    }

    /// R-06: the Mac woke; see `ConduitClient.probeNow`.
    func probeNow() {
        client?.probeNow()
    }

    func disconnect() {
        autoConnectTask?.cancel()
        autoConnectTask = nil
        client?.disconnect()
    }

    func resetClient() {
        autoConnectTask?.cancel()
        autoConnectTask = nil
        stopLatencyProbe()
        sessionSubscription?.cancel()
        sessionSubscription = nil
        usbSubscription?.cancel()
        usbSubscription = nil
        // The next client may be another phone's: nothing may reach this one through it.
        cable = .unknown
        usbAdbAttached = false
        AdbTarget.shared.serial = nil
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
        setPeer(nil)
        lastError = nil
        // The next client counts sessions from 0 again; the tracker keys starts on the level.
        let edges = sessionEdges.observe(active: false, epoch: sessionEpoch, peerKnown: false)
        onChange?()
        edges.forEach { onSessionEdge?($0) }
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

    /// The only entry point for tunnel state (R-02): one snapshot, applied as a whole.
    private func apply(_ snapshot: SessionSnapshot) {
        if snapshot.state != state {
            Self.log.info("state: \(String(describing: snapshot.state), privacy: .public)")
        }
        state = snapshot.state
        // Connecting again can end with the same route over another network of this Mac.
        let newSession = snapshot.epoch != sessionEpoch
        sessionEpoch = snapshot.epoch
        if snapshot.peer != peer { setPeer(snapshot.peer) }
        let route: ActiveRoute = snapshot.state == .active ? snapshot.route : .disconnected
        if snapshot.state != .active { latency.set(nil) }
        if route != activeRoute || (newSession && isWifiRoute) { applyRoute(route) }
        updateConnectionProblem(snapshot.problem)
        updateLatencyProbe()
        let edges = sessionEdges.observe(active: snapshot.state == .active,
                                         epoch: snapshot.epoch,
                                         peerKnown: snapshot.peer != nil)
        onChange?()
        edges.forEach { onSessionEdge?($0) }
    }

    /// A changed route only: snapshots also arrive for the peer and the problem, and the
    /// interface lookup and LAN-host persistence must not run for those.
    private func applyRoute(_ newRoute: ActiveRoute) {
        // Route kind only: never the phone's address.
        let kind: String
        switch newRoute {
        case .usb: kind = "usb"
        case .wifi: kind = "wifi"
        case .disconnected: kind = "none"
        }
        Self.log.info("route: \(kind, privacy: .public)")
        activeRoute = newRoute
        if case .wifi(let host, _) = newRoute {
            routeInterface = interfaceCarrying(host)
        } else {
            routeInterface = nil
        }
        updateRouteMedium()
        if case .wifi(let host, _) = newRoute {
            onLanRouteConnected?(host)
        }
    }

    private func setPeer(_ info: PeerInfo?) {
        peer = info
        deviceModel = info?.deviceModel
        peerDescription = info.map { "\($0.deviceModel) (\(AppDetailsText.android(Int($0.sdkInt))))" }
    }

    /// From the session's own address, which also answers for a phone behind the router.
    private func interfaceCarrying(_ host: String) -> String? {
        client?.lanLocalAddress().flatMap(LanHostInspector.interface(having:)) ?? LanHostInspector.interface(reaching: host)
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
            // This Mac no longer has the address the session runs on (Wi-Fi off or turned into an
            // access point, a cable pulled): ask now instead of waiting for the ping timeout.
            if let own = client?.lanLocalAddress(), LanHostInspector.interface(having: own) == nil { probeNow() }
            routeInterface = interfaceCarrying(host)
        }
        let medium = routeMedium
        updateRouteMedium()
        let blocked = lanDialBlocked
        updateLanDialBlocked()
        if medium != routeMedium || blocked != lanDialBlocked { onChange?() }
    }

    /// The active phone was just paired over the cable. It opens its door anew for the new key, and arming Wireless
    /// scrcpy restarts its adb: a link that breaks off in that moment is no fault anybody has to hear about.
    /// (`just_paired` in `state.rs` on Linux.)
    func justPairedOverUsb() {
        quietUntil = Date().addingTimeInterval(Self.quietAfterPairing)
        Task { [weak self] in
            try? await Task.sleep(nanoseconds: UInt64((Self.quietAfterPairing + 0.1) * 1_000_000_000))
            guard let self, self.connectionProblem != self.reportedProblem else { return }
            self.updateConnectionProblem(self.reportedProblem)
            self.onChange?()
        }
    }

    private static let quietAfterPairing: TimeInterval = 12
    private var quietUntil = Date.distantPast
    private var reportedProblem: ConnectionProblem?

    /// The transport's last failure, so "Reconnecting…" can say why. Contains no secrets.
    private func updateConnectionProblem(_ reported: ConnectionProblem?) {
        reportedProblem = reported
        let isGuess = ![nil, .pausedOnPhone, .turnedOffOnPhone, .authRejected].contains(reported)
        let problem: ConnectionProblem? = state == .active || (isGuess && Date() < quietUntil) ? nil : reported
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
        // With several phones the "no" can come from another one, at an address this one had or
        // might have (a hotspot, the way out to the internet), while this one just isn't there.
        if p == .authRejected, SessionSecretStore.roster.phones.count > 1 {
            return "This phone isn't answering. Check that Conduit is on there and both use the same network. If it was reset or paired elsewhere, pair it again."
        }
        guard p == .localNetworkBlocked else { return Self.describe(p, mode: transportMode) }
        if localNetworkBlocked {
            return Self.describe(.localNetworkBlocked, mode: transportMode)
                + " This copy of Conduit is at \(Bundle.main.bundleURL.path)."
        }
        let hosts = lanEndpointHosts
        let list = hosts.isEmpty ? "none" : hosts.joined(separator: ", ")
        return "Your phone's saved address (\(list)) isn't on the network this Mac is using. Put both on the same Wi-Fi or the phone's hotspot, or pair it again."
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
            return "This Mac doesn't know your phone's address on Wi-Fi yet. Put both on the same Wi-Fi or the phone's hotspot and pair again."
        case .phoneUnreachable:
            return "Your phone isn't answering on Wi-Fi. Check both are on the same network and Conduit is running on the phone."
        case .connectionRefused:
            return "Your phone refused the connection. On the phone, open Conduit › Connect and turn on Wi-Fi."
        case .authRejected:
            return "Your phone doesn't know this Mac any more. Plug it in and it pairs again by itself, or choose Pair a phone."
        case .pausedOnPhone:
            return "You disconnected this Mac on the phone. Tap Reconnect in Conduit on the phone and it reconnects by itself."
        case .turnedOffOnPhone:
            return "Conduit is turned off on the phone. Turn it on in the Conduit app on the phone and it reconnects by itself."
        case .usbUnavailable:
            return mode == .usbOnly
                ? "No phone on the cable. Plug it in, or set Connection mode to Auto in Settings."
                : "The phone isn't plugged in, and this Mac doesn't know its address on Wi-Fi yet. Plug it in, or choose Pair a phone."
        case .other:
            // The cause is in the log ("connection problem"); it says nothing to a person.
            return "The connection to your phone broke off. Conduit tries again by itself."
        }
    }

    // MARK: Latency badge

    private static let latencyInterval: Duration = .seconds(15)

    /// Measures round-trip latency right after a route comes up and then every 15 s. Failures
    /// are not surfaced: the tunnel's own keepalive reports real disconnects.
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
                try? await Task.sleep(for: Self.latencyInterval)
            }
        }
    }

    private func stopLatencyProbe() {
        latencyTask?.cancel()
        latencyTask = nil
    }

    // MARK: USB presence

    private func applyCable(_ next: UsbCableState) {
        // Unknown means adb is restarting: keep the last answer so USB features (Mirror, PC
        // Mode) are not switched off for those seconds.
        guard next != .unknown else { return }
        let plugged = next.serial != nil && next.serial != cable.serial
        let changed = next != cable
        cable = next
        let serial = SessionSecretStore.roster.addressable(next)
        AdbTarget.shared.serial = serial
        if case .mine(let proven) = next { onCableProven?(proven) }
        // Plugging the cable in connects a paired Mac that sits disconnected, even after a
        // manual Disconnect: the cable is the user asking for it. While reconnecting, the
        // tunnel itself retries at once. Another phone on the cable asks for nothing.
        if plugged, state == .disconnected, let client {
            switch next {
            case .mine, .unproven: client.connect()
            default: break
            }
        }
        let attached = serial != nil
        if attached != usbAdbAttached {
            usbAdbAttached = attached
            Self.log.info("usb phone: \(attached ? "attached" : "detached", privacy: .public)")
            if !attached { onUsbDetached?() }
        } else if !changed {
            return
        }
        onChange?()
    }

    /// A phone was paired, unpaired or recognised: the live client learns the serials again.
    func updateUsbRule() {
        client?.setUsbPhonePolicy(policy: UsbPhonePolicy(SessionSecretStore.roster.usbRule))
        applyCable(cable)
    }

    /// File transfers that a switch to another phone would cut off.
    func activeTransferCount() async -> Int {
        guard let client else { return 0 }
        return await Task.detached(priority: .userInitiated) { client.vfsActiveTransfers().count }.value
    }

    // MARK: Transport mode persistence

    private static let modePrefKey = DefaultsKey.transportMode.rawValue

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
        // Conduit's own comes last: whoever has adb goes on with that one, for everything on this Mac.
        return ToolPath.adb.find(candidates + [Bundle.main.path(forResource: "adb", ofType: nil)].compactMap { $0 })
    }
}
