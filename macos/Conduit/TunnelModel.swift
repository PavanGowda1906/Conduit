import Foundation

/// Bridges the Rust tunnel into main-actor UI state. No blocking calls happen here:
/// `connect`/`disconnect` only enqueue commands and `sendPing` is async.
@MainActor
final class TunnelModel {
    private(set) var state: ConnState = .disconnected
    private(set) var lastError: String?
    private(set) var lastPingMillis: UInt64?
    var onChange: (() -> Void)?
    /// Called once, when the Rust client is first created.
    var onClientCreated: ((ConduitClient) -> Void)?

    private var client: ConduitClient?
    private var subscription: StateSubscription?

    private final class Bridge: StateListener, @unchecked Sendable {
        let forward: @Sendable (ConnState) -> Void
        init(_ forward: @escaping @Sendable (ConnState) -> Void) { self.forward = forward }
        func onState(state: ConnState) { forward(state) }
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
                client = c
                onClientCreated?(c)
                subscription = c.subscribeState(listener: Bridge { [weak self] state in
                    Task { @MainActor in self?.apply(state) }
                })
            }
            lastError = nil
            client?.connect()
        } catch {
            lastError = error.localizedDescription
            onChange?()
        }
    }

    func disconnect() {
        client?.disconnect()
    }

    func resetClient() {
        subscription?.cancel()
        subscription = nil
        client?.disconnect()
        client = nil
        state = .disconnected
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
        onChange?()
    }

    static func locateADB() -> String? {
        let candidates = ["/opt/homebrew/bin/adb", "/usr/local/bin/adb",
                          NSHomeDirectory() + "/Library/Android/sdk/platform-tools/adb"]
        return candidates.first { FileManager.default.isExecutableFile(atPath: $0) }
    }
}
