import Foundation

/// Bridges the Rust tunnel into main-actor UI state. No blocking calls happen here:
/// `connect`/`disconnect` only enqueue commands and `sendPing` is async.
@MainActor
final class TunnelModel {
    private(set) var state: ConnState = .disconnected
    private(set) var activeRoute: ActiveRoute = .disconnected
    private(set) var transportMode: TransportMode = TunnelModel.loadSavedTransportMode()
    private(set) var lastError: String?
    private(set) var lastPingMillis: UInt64?
    var onChange: (() -> Void)?
    /// Called once, when the Rust client is first created.
    var onClientCreated: ((ConduitClient) -> Void)?
    /// Called whenever a Wi-Fi route connects so the peer's IP can be persisted cleanly off main actor.
    var onLanRouteConnected: ((String) -> Void)?

    private var client: ConduitClient?
    private var subscription: StateSubscription?
    private var routeSubscription: RouteSubscription?
    private var pendingEndpoints: [LanEndpoint] = []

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

    func connect() {
        do {
            if client == nil {
                let secret = try SessionSecretStore.load()
                let adb = Self.locateADB()
                let c = try ConduitClient(secret: secret, port: 27777, adbPath: adb, adbSerial: nil)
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
        client?.disconnect()
    }

    func resetClient() {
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

    func reconnectAfterPairing() {
        resetClient()
        connect()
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
        }
        onChange?()
    }

    private func applyRoute(_ newRoute: ActiveRoute) {
        activeRoute = newRoute
        if case .wifi(let host, _) = newRoute {
            onLanRouteConnected?(host)
        }
        onChange?()
    }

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

    static func locateADB() -> String? {
        let candidates = ["/opt/homebrew/bin/adb", "/usr/local/bin/adb",
                          NSHomeDirectory() + "/Library/Android/sdk/platform-tools/adb"]
        return candidates.first { FileManager.default.isExecutableFile(atPath: $0) }
    }
}
