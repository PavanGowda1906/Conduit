import ConduitHelpers
import Foundation

/// Bridges the Rust tunnel into main-actor UI state. No blocking calls happen here:
/// `connect`/`disconnect` only enqueue commands and `sendPing` is async.
@MainActor
final class TunnelModel {
    static let companionPort: UInt16 = 27777

    private(set) var state: ConnState = .disconnected
    private(set) var activeRoute: ActiveRoute = .disconnected
    private(set) var transportMode: TransportMode = TunnelModel.loadSavedTransportMode()
    private(set) var lastError: String?
    private(set) var lastPingMillis: UInt64?
    /// True while an ADB device is attached over USB (not ADB-over-TCP). Refreshed off the main
    /// actor whenever the route changes and periodically while on Wi-Fi.
    private(set) var usbAdbAttached = false
    var onChange: (() -> Void)?
    /// Called once, when the Rust client is first created.
    var onClientCreated: ((ConduitClient) -> Void)?
    /// Called whenever a Wi-Fi route connects so the peer's IP can be persisted cleanly off main actor.
    var onLanRouteConnected: ((String) -> Void)?

    private var client: ConduitClient?
    private var subscription: StateSubscription?
    private var routeSubscription: RouteSubscription?
    private var pendingEndpoints: [LanEndpoint] = []
    private var autoConnectTask: Task<Void, Never>?
    private var latencyTask: Task<Void, Never>?
    private var usbProbeTask: Task<Void, Never>?

    private final class Bridge: StateListener, @unchecked Sendable {
        let forward: @Sendable (ConnState) -> Void
        init(_ forward: @escaping @Sendable (ConnState) -> Void) { self.forward = forward }
        func onState(state: ConnState) { forward(state) }
    }

    private final class RouteBridge: RouteListener, @unchecked Sendable {
        let forward: @Sendable (ActiveRoute) -> Void
        init(_ forward: @escaping @Sendable (ActiveRoute) -> Void) { self.forward = forward }
        func onRoute(route: ActiveRoute) { forward(route) }
    }

    var deviceModel: String? { client?.peerInfo()?.deviceModel }

    var peerDescription: String? {
        guard let info = client?.peerInfo() else { return nil }
        return "\(info.deviceModel) (Android API \(info.sdkInt))"
    }

    var isWifiRoute: Bool {
        if case .wifi = activeRoute { return true }
        return false
    }

    /// scrcpy-backed features (Mirror, PC Mode, Phone Camera) need an ADB device on USB.
    /// They are blocked only when the tunnel runs over Wi-Fi and no USB device is attached.
    var usbStreamingBlocked: Bool { isWifiRoute && !usbAdbAttached }

    /// Live route badge, e.g. `USB · 2 ms` or `Wi-Fi · 4 ms`; nil when not connected.
    var routeBadge: String? {
        guard state == .active else { return nil }
        let name: String
        switch activeRoute {
        case .usb: name = "USB"
        case .wifi: name = "Wi-Fi"
        case .disconnected: return nil
        }
        guard let ms = lastPingMillis else { return name }
        return "\(name) · \(ms) ms"
    }

    func connect() {
        autoConnectTask?.cancel()
        autoConnectTask = nil
        do {
            if client == nil {
                let secret = try SessionSecretStore.load()
                let adb = Self.locateADB()
                let c = try ConduitClient(secret: secret, port: Self.companionPort, adbPath: adb, adbSerial: nil)
                c.setTransportMode(mode: transportMode)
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
        try? client?.setLanEndpoints(endpoints: endpoints)
    }

    func setTransportMode(_ mode: TransportMode) {
        guard mode != transportMode else { return }
        transportMode = mode
        Self.saveTransportMode(mode)
        client?.setTransportMode(mode: mode)
        onChange?()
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
        subscription?.cancel()
        subscription = nil
        routeSubscription?.cancel()
        routeSubscription = nil
        client?.disconnect()
        client = nil
        state = .disconnected
        activeRoute = .disconnected
        lastPingMillis = nil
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
        lastPingMillis = ms
        if let error { lastError = error }
        onChange?()
    }

    private func apply(_ newState: ConnState) {
        state = newState
        if newState != .active {
            activeRoute = .disconnected
            lastPingMillis = nil
        }
        updateLatencyProbe()
        onChange?()
    }

    private func applyRoute(_ newRoute: ActiveRoute) {
        activeRoute = newRoute
        if case .wifi(let host, _) = newRoute {
            onLanRouteConnected?(host)
        }
        updateLatencyProbe()
        refreshUsbPresence()
        onChange?()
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
                if let ms, self.lastPingMillis != ms {
                    self.lastPingMillis = ms
                    self.onChange?()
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

    private static let usbProbeInterval: Duration = .seconds(10)

    /// Runs `adb devices` off the main actor. While the route is Wi-Fi it repeats every 10 s so
    /// plugging in a cable re-enables Mirror / PC Mode / Camera without a reconnect.
    func refreshUsbPresence() {
        usbProbeTask?.cancel()
        guard let adb = Self.locateADB() else {
            setUsbAttached(false)
            return
        }
        usbProbeTask = Task { [weak self] in
            while !Task.isCancelled {
                let attached = await Task.detached(priority: .utility) {
                    Self.probeUsbDevice(adbPath: adb)
                }.value
                guard !Task.isCancelled, let self else { return }
                self.setUsbAttached(attached)
                guard self.isWifiRoute else { return }
                try? await Task.sleep(for: Self.usbProbeInterval)
            }
        }
    }

    private func setUsbAttached(_ attached: Bool) {
        guard attached != usbAdbAttached else { return }
        usbAdbAttached = attached
        onChange?()
    }

    nonisolated private static func probeUsbDevice(adbPath: String) -> Bool {
        let proc = Process()
        let pipe = Pipe()
        proc.executableURL = URL(fileURLWithPath: adbPath)
        proc.arguments = ["devices"]
        proc.standardInput = FileHandle.nullDevice
        proc.standardOutput = pipe
        proc.standardError = FileHandle.nullDevice
        do {
            try proc.run()
        } catch {
            return false
        }
        let deadline = Date().addingTimeInterval(3.0)
        while proc.isRunning && Date() < deadline {
            Thread.sleep(forTimeInterval: 0.02)
        }
        if proc.isRunning {
            proc.terminate()
            return false
        }
        let data = pipe.fileHandleForReading.readDataToEndOfFile()
        let output = String(decoding: data, as: UTF8.self)
        return AdbDeviceList.hasUsbDevice(adbDevicesOutput: output)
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
