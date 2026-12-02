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
    var isQrPanelVisible: Bool { qrPanel.isVisible }
    var onChange: (() -> Void)?
    var onPairingCompleted: ((_ peerId: String, _ lastLanHost: String?) -> Void)?
    var onRequestPairViaCode: (() -> Void)?

    private let tunnel: TunnelModel
    private let onBeforeUnpair: () -> Void
    private let qrPanel = PairingQRPanelController()
    private var activeQrSession: PairingSessionHandle?
    private var qrCancelledByUser = false
    private var qrGeneration: UInt64 = 0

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

        let result: Result<(creds: PairedCredentials, lastLanHost: String?), Error> = await Task.detached(priority: .userInitiated) {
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
                let lanHost = parsed.host == "127.0.0.1" ? nil : parsed.host
                try SessionSecretStore.save(
                    sessionKey: creds.sessionKey,
                    peerId: creds.peerId,
                    deviceName: creds.deviceName,
                    lastLanHost: lanHost
                )
                return .success((creds, lanHost))
            } catch {
                return .failure(error)
            }
        }.value

        isPairing = false
        switch result {
        case .success(let outcome):
            pairedPeerId = outcome.creds.peerId
            pairedDeviceName = outcome.creds.deviceName
            lastSasCode = outcome.creds.sasCode
            lastError = nil
            onPairingCompleted?(outcome.creds.peerId, outcome.lastLanHost)
            tunnel.reconnectAfterPairing()
            onChange?()
            return .success(outcome.creds)
        case .failure(let error):
            lastError = error.localizedDescription
            onChange?()
            return .failure(error)
        }
    }

    func focusQrPanel() {
        qrPanel.bringToFront()
    }

    /// Immediately opens `PairingQRPanel` in loading state, binds an ephemeral P-256 listener on
    /// the highest-priority active private IPv4 interface, and surfaces actionable Retry / USB
    /// fallback UI if binding or interface detection fails.
    func startQrPairing() {
        if qrPanel.isVisible && isPairing {
            qrPanel.bringToFront()
            return
        }
        guard !isPairing else { return }

        isPairing = true
        qrCancelledByUser = false
        qrGeneration &+= 1
        let gen = qrGeneration
        lastError = nil
        onChange?()

        qrPanel.showLoading(
            onCancel: { [weak self] in self?.cancelQrPairing() },
            onRetry: { [weak self] in self?.retryQrPairing() },
            onPairViaCode: { [weak self] in
                self?.cancelQrPairing()
                self?.qrPanel.dismiss()
                self?.onRequestPairViaCode?()
            }
        )

        let hostName = ProcessInfo.processInfo.hostName.isEmpty ? "Mac" : ProcessInfo.processInfo.hostName
        Task { [weak self] in
            guard let self else { return }
            let bindIface = await Task.detached(priority: .userInitiated) {
                LanHostInspector.preferredPrivateInterface()
            }.value
            guard gen == self.qrGeneration, !self.qrCancelledByUser else { return }

            guard let bindIface else {
                self.isPairing = false
                let msg = "No active local network interface found (checked Wi-Fi en0, Ethernet en*, bridge*, and USB tether)."
                self.lastError = msg
                self.onChange?()
                self.qrPanel.showError(msg)
                return
            }

            do {
                let session = try await startPairingSession(bindHost: bindIface.ip, deviceName: hostName)
                guard gen == self.qrGeneration, !self.qrCancelledByUser else {
                    session.cancel()
                    return
                }
                self.activeQrSession = session
                let uri = session.uri()
                let parsed = try? parsePairingUri(uri: uri)
                self.qrPanel.showListening(
                    uri: uri,
                    host: parsed?.host ?? bindIface.ip,
                    interfaceName: bindIface.name,
                    port: parsed?.port ?? 0,
                    ttlSeconds: 120
                )

                let res = try await Task.detached(priority: .userInitiated) { () -> LanPairingResult in
                    let paired = try await session.awaitResult()
                    try SessionSecretStore.save(
                        sessionKey: paired.sessionKey,
                        peerId: paired.peerId,
                        deviceName: paired.deviceName,
                        lastLanHost: paired.remoteHost
                    )
                    return paired
                }.value

                guard gen == self.qrGeneration, !self.qrCancelledByUser else { return }
                self.activeQrSession = nil
                self.isPairing = false
                self.pairedPeerId = res.peerId
                self.pairedDeviceName = res.deviceName
                self.lastSasCode = res.sasCode
                self.lastError = nil
                self.qrPanel.showCompleted(deviceName: res.deviceName, sasCode: res.sasCode)
                self.onPairingCompleted?(res.peerId, res.remoteHost)
                self.tunnel.reconnectAfterPairing()
                self.onChange?()
            } catch {
                guard gen == self.qrGeneration else { return }
                self.activeQrSession = nil
                self.isPairing = false
                if !self.qrCancelledByUser {
                    self.lastError = error.localizedDescription
                    self.qrPanel.showError(error.localizedDescription)
                }
                self.onChange?()
            }
        }
    }

    private func retryQrPairing() {
        qrGeneration &+= 1
        qrCancelledByUser = false
        activeQrSession?.cancel()
        activeQrSession = nil
        isPairing = false
        startQrPairing()
    }

    func cancelQrPairing() {
        qrCancelledByUser = true
        qrGeneration &+= 1
        activeQrSession?.cancel()
        activeQrSession = nil
        isPairing = false
        onChange?()
    }

    func unpair() {
        cancelQrPairing()
        qrPanel.dismiss()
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
