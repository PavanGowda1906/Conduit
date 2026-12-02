import Foundation

/// Coordinates out-of-band pairing (`conduit://pair?...`), Keychain storage via
/// `SessionSecretStore`, and clean `TunnelModel` reconnection / unpairing.
/// All Rust FFI, ADB forwarding, and Keychain calls run off the main actor.
@MainActor
final class PairingController: ObservableObject {
    @Published private(set) var isPairing = false
    @Published private(set) var pairedPeerId: String?
    @Published private(set) var pairedDeviceName: String?
    @Published private(set) var lastSasCode: String?
    @Published private(set) var lastError: String?

    var isPaired: Bool { pairedPeerId != nil }
    var onChange: (() -> Void)?

    private let tunnel: TunnelModel
    private let onBeforeUnpair: () -> Void

    init(tunnel: TunnelModel, onBeforeUnpair: @escaping () -> Void = {}) {
        self.tunnel = tunnel
        self.onBeforeUnpair = onBeforeUnpair
        refreshMetadata()
    }

    func refreshMetadata() {
        Task { [weak self] in
            let meta = await Task.detached(priority: .utility) {
                SessionSecretStore.currentMetadata()
            }.value
            guard let self else { return }
            self.pairedPeerId = meta?.peerId
            self.pairedDeviceName = meta?.deviceName
            self.onChange?()
        }
    }

    @discardableResult
    func pair(uri: String) async -> Result<PairedCredentials, Error> {
        let trimmed = uri.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            let err = PairingControllerError.emptyUri
            lastError = err.localizedDescription
            onChange?()
            return .failure(err)
        }
        guard !isPairing else {
            let err = PairingControllerError.alreadyInProgress
            return .failure(err)
        }

        isPairing = true
        lastError = nil
        onChange?()

        let hostName = ProcessInfo.processInfo.hostName.isEmpty ? "Mac" : ProcessInfo.processInfo.hostName
        let adbPath = TunnelModel.locateADB()

        let result: Result<PairedCredentials, Error> = await Task.detached(priority: .userInitiated) {
            do {
                let parsed = try parsePairingUri(uri: trimmed)
                var forwardedPort: UInt16?
                if parsed.host == "127.0.0.1", let adbPath {
                    if Self.runAdb(adbPath: adbPath, args: ["forward", "tcp:\(parsed.port)", "tcp:\(parsed.port)"]) {
                        forwardedPort = parsed.port
                    }
                }
                defer {
                    if let port = forwardedPort, let adbPath {
                        _ = Self.runAdb(adbPath: adbPath, args: ["forward", "--remove", "tcp:\(port)"])
                    }
                }

                let creds = try await pairFromUri(uri: trimmed, hostName: hostName)
                try SessionSecretStore.save(
                    sessionKey: creds.sessionKey,
                    peerId: creds.peerId,
                    deviceName: creds.deviceName
                )
                return .success(creds)
            } catch {
                return .failure(error)
            }
        }.value

        isPairing = false
        switch result {
        case .success(let creds):
            pairedPeerId = creds.peerId
            pairedDeviceName = creds.deviceName
            lastSasCode = creds.sasCode
            lastError = nil
            tunnel.reconnectAfterPairing()
        case .failure(let error):
            lastError = error.localizedDescription
        }
        onChange?()
        return result
    }

    func unpair() {
        guard !isPairing else { return }
        onBeforeUnpair()
        tunnel.resetClient()
        Task { [weak self] in
            let err: Error? = await Task.detached(priority: .userInitiated) {
                do {
                    try SessionSecretStore.unpair()
                    return nil
                } catch {
                    return error
                }
            }.value
            guard let self else { return }
            if let err {
                self.lastError = err.localizedDescription
            } else {
                self.pairedPeerId = nil
                self.pairedDeviceName = nil
                self.lastSasCode = nil
                self.lastError = nil
            }
            self.onChange?()
        }
    }

    nonisolated private static func runAdb(adbPath: String, args: [String]) -> Bool {
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: adbPath)
        proc.arguments = args
        proc.standardInput = FileHandle.nullDevice
        proc.standardOutput = FileHandle.nullDevice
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
        return proc.terminationStatus == 0
    }
}

enum PairingControllerError: Error, LocalizedError {
    case emptyUri
    case alreadyInProgress

    var errorDescription: String? {
        switch self {
        case .emptyUri:
            return "Enter a conduit://pair code."
        case .alreadyInProgress:
            return "A pairing attempt is already in progress."
        }
    }
}
