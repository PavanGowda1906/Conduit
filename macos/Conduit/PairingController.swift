import AppKit
import ConduitHelpers
import Foundation

/// Coordinates out-of-band pairing (`conduit://pair?...`), Keychain storage via
/// `SessionSecretStore`, and clean `TunnelModel` reconnection / unpairing.
/// All Rust FFI, ADB forwarding, and Keychain calls run off the main actor.
@MainActor
final class PairingController: ObservableObject {
    @Published private(set) var isPairing = false
    @Published private(set) var pairedPeerId: String?
    @Published private(set) var pairedDeviceName: String?
    @Published private(set) var lastError: String?
    @Published private(set) var lastLanHost: String?
    /// The stored pairing has been read once; until then `isPaired` means nothing.
    @Published private(set) var isMetadataLoaded = false

    var isPaired: Bool { pairedPeerId != nil }
    var onChange: (() -> Void)?
    /// Fired the instant credentials are stored, before the tunnel reconnects. `remoteHost` is the
    /// phone's LAN address when pairing ran over the network (nil for USB-forwarded codes).
    var onPairingCompleted: ((_ peerId: String, _ remoteHost: String?) -> Void)?
    var onRequestPairViaCode: (() -> Void)?

    private let tunnel: TunnelModel
    /// Runs before the client is torn down on Unpair; awaited, so the Finder volume is ejected
    /// (off the main actor) while the WebDAV server still answers (F-23).
    private let onBeforeUnpair: @MainActor () async -> Void
    /// True while an Unpair is tearing down; blocks a second Unpair and new pairing attempts.
    private var isUnpairing = false
    private let qrPanel = PairingQRPanelController()
    private var activeQrSession: PairingSessionHandle?
    private var qrCancelledByUser = false
    private var qrGeneration: UInt64 = 0
    /// Interface the user picked in the QR panel switcher; survives Retry.
    private var preferredQrInterfaceId: String?
    /// Interface the current listener is bound to.
    private var activeQrInterfaceId: String?
    private var postPairTimeout: Task<Void, Never>?
    /// True from QR pairing success until the tunnel goes active (drives the panel status row).
    private var awaitingPostPairConnect = false

    init(tunnel: TunnelModel, onBeforeUnpair: @escaping @MainActor () async -> Void = {}) {
        self.tunnel = tunnel
        self.onBeforeUnpair = onBeforeUnpair
        refreshMetadata()
    }

    func refreshMetadata() {
        Task { [weak self] in
            let creds = await Task.detached(priority: .utility) {
                try? SessionSecretStore.loadCredentials()
            }.value
            guard let self else { return }
            self.pairedPeerId = creds?.peerId
            self.pairedDeviceName = creds?.deviceName
            self.lastLanHost = creds?.lastLanHost
            self.isMetadataLoaded = true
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
        guard !isPairing, !isUnpairing else {
            let err = PairingControllerError.alreadyInProgress
            return .failure(err)
        }

        isPairing = true
        lastError = nil
        onChange?()

        let adbPath = TunnelModel.locateADB()

        let result: Result<(creds: PairedCredentials, lastLanHost: String?), Error> = await Task.detached(priority: .userInitiated) {
            var forwardedPort: UInt16?
            let outcome: Result<(creds: PairedCredentials, lastLanHost: String?), Error>
            do {
                let parsed = try parsePairingUri(uri: trimmed)
                if parsed.host == "127.0.0.1", let adbPath,
                   await Self.runAdb(adbPath: adbPath, args: ["forward", "tcp:\(parsed.port)", "tcp:\(parsed.port)"]) {
                    forwardedPort = parsed.port
                }
                // F-60: `hostName` may do a blocking name lookup: never on the main actor.
                let creds = try await pairFromUri(uri: trimmed, hostName: Self.pairingDeviceName())
                let lanHost = parsed.host == "127.0.0.1" ? nil : parsed.host
                try SessionSecretStore.save(
                    sessionKey: creds.sessionKey,
                    peerId: creds.peerId,
                    deviceName: creds.deviceName,
                    lastLanHost: lanHost
                )
                outcome = .success((creds, lanHost))
            } catch {
                outcome = .failure(error)
            }
            if let port = forwardedPort, let adbPath {
                _ = await Self.runAdb(adbPath: adbPath, args: ["forward", "--remove", "tcp:\(port)"])
            }
            return outcome
        }.value

        isPairing = false
        switch result {
        case .success(let outcome):
            pairedPeerId = outcome.creds.peerId
            pairedDeviceName = outcome.creds.deviceName
            lastLanHost = outcome.lastLanHost
            lastError = nil
            finishPairing(peerId: outcome.creds.peerId, remoteHost: outcome.lastLanHost)
            onChange?()
            return .success(outcome.creds)
        case .failure(let error):
            lastError = error.localizedDescription
            onChange?()
            return .failure(error)
        }
    }

    /// True while QR or code pairing is open or running: USB auto-pairing waits.
    var isBusy: Bool { isPairing || isUnpairing || qrPanel.isVisible }

    /// Zero-click pairing with the Conduit phone on USB `serial` (`UsbAutoPairPolicy`): no panel
    /// and no confirm, because the adb-authorized cable is the user's consent and the phone shows
    /// a notice. Keychain and adb work run off the main actor; on success the tunnel reconnects
    /// exactly as after any pairing. Failures are returned, not shown: the caller retries quietly.
    func autoPairOverUsb(serial: String) async -> Result<String, Error> {
        guard !isBusy else { return .failure(PairingControllerError.alreadyInProgress) }
        guard let adbPath = TunnelModel.locateADB() else { return .failure(PairingControllerError.noAdb) }
        isPairing = true
        onChange?()
        let result: Result<PairedCredentials, Error> = await Task.detached(priority: .userInitiated) {
            do {
                let creds = try await pairOverUsb(adbPath: adbPath, serial: serial, hostName: Self.pairingDeviceName())
                try SessionSecretStore.save(
                    sessionKey: creds.sessionKey,
                    peerId: creds.peerId,
                    deviceName: creds.deviceName,
                    lastLanHost: nil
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
            lastLanHost = nil
            lastError = nil
            finishPairing(peerId: creds.peerId, remoteHost: nil)
            onChange?()
            return .success(creds.deviceName)
        case .failure(let error):
            onChange?()
            return .failure(error)
        }
    }

    /// Opens the QR panel, or focuses it if a pairing window is already showing. When a phone is
    /// already paired, the user confirms replacing it first (F-01); a first pairing asks nothing.
    func presentQrPairing() {
        if qrPanel.isVisible {
            qrPanel.bringToFront()
            return
        }
        guard !isUnpairing else { return }
        if QrPairingPolicy.needsReplaceConfirmation(isPaired: isPaired), !confirmReplacingPairing() { return }
        startQrPairing()
    }

    private func confirmReplacingPairing() -> Bool {
        if #available(macOS 14.0, *) {
            NSApp.activate()
        } else {
            NSApp.activate(ignoringOtherApps: true)
        }
        let alert = NSAlert()
        alert.alertStyle = .warning
        alert.messageText = "Replace the Paired Phone?"
        let name = pairedDeviceName.map { "\"\($0)\"" } ?? "a phone"
        alert.informativeText = "This Mac is paired with \(name). Pairing a phone now replaces that pairing once the new phone scans the code."
        alert.addButton(withTitle: "Pair New Phone")
        alert.addButton(withTitle: "Cancel")
        return alert.runModal() == .alertFirstButtonReturn
    }

    /// Asks the app to show the paste-a-`conduit://pair`-code dialog.
    func requestPairViaCode() {
        onRequestPairViaCode?()
    }

    /// Immediately opens `PairingQRPanel` in loading state, binds an ephemeral P-256 listener on
    /// the chosen (default: highest-priority, Wi-Fi first) private IPv4 interface, and surfaces
    /// Retry / code fallback UI if binding or interface detection fails.
    func startQrPairing() {
        if qrPanel.isVisible && isPairing {
            qrPanel.bringToFront()
            return
        }
        guard !isPairing, !isUnpairing else { return }

        isPairing = true
        awaitingPostPairConnect = false
        qrCancelledByUser = false
        qrGeneration &+= 1
        let gen = qrGeneration
        lastError = nil
        onChange?()

        Task { [weak self] in
            guard let self else { return }
            let (options, hostName) = await Task.detached(priority: .userInitiated) {
                (LanHostInspector.pairingInterfaceOptions(), Self.pairingDeviceName())
            }.value
            guard gen == self.qrGeneration, !self.qrCancelledByUser else { return }

            let chosen = options.first { $0.id == self.preferredQrInterfaceId } ?? options.first
            self.activeQrInterfaceId = chosen?.id
            self.qrPanel.showLoading(
                interfaces: options,
                selectedInterfaceId: chosen?.id,
                onCancel: { [weak self] in self?.cancelQrPairing() },
                onRetry: { [weak self] in self?.retryQrPairing() },
                onPairViaCode: { [weak self] in
                    self?.cancelQrPairing()
                    self?.qrPanel.dismiss()
                    self?.onRequestPairViaCode?()
                },
                onSelectInterface: { [weak self] option in self?.selectQrInterface(option) }
            )

            guard let chosen else {
                self.isPairing = false
                let msg = "No active local network found. Checked Wi-Fi (en0), Ethernet (en*), bridge*, and USB tether."
                self.lastError = msg
                self.onChange?()
                self.qrPanel.showError(msg)
                return
            }
            await self.runQrSession(on: chosen, hostName: hostName, generation: gen)
        }
    }

    private func runQrSession(on iface: PairingInterfaceOption, hostName: String, generation gen: UInt64) async {
        do {
            let session = try await startPairingSession(bindHost: iface.endpoint.ip, deviceName: hostName)
            guard gen == qrGeneration, !qrCancelledByUser else {
                session.cancel()
                return
            }
            activeQrSession = session
            let uri = session.uri()
            let parsed = try? parsePairingUri(uri: uri)
            qrPanel.showListening(uri: uri, interface: iface, port: parsed?.port ?? 0, ttlSeconds: 120)
            // Plan 1.3: a phone that cannot reach this Mac (behind a router) listens instead and
            // says where over Bluetooth; dial it into this same session. Ends with the QR.
            let finder = (try? BleLink.forPairingUri(uri: uri)).map { BleLocator(pairingLink: $0, retry: 5) }
            finder?.onEndpoints = { (endpoints: [LanEndpointHelpers.EndpointCandidate]) in
                for ep in endpoints {
                    Task.detached(priority: .userInitiated) { try? await session.dialPhone(host: ep.host, port: ep.port) }
                }
            }
            finder?.setWanted(true)
            defer { finder?.setWanted(false) }

            let res = try await Task.detached(priority: .userInitiated) { () -> LanPairingResult in
                try await session.awaitResult()
            }.value

            // F-01: nothing is stored unless this attempt is still current and not cancelled.
            // Passing this check is the commit point: the save below always finishes the pairing,
            // so the Keychain and the live client never disagree.
            guard QrPairingPolicy.mayStore(
                resultGeneration: gen, currentGeneration: qrGeneration, cancelledByUser: qrCancelledByUser
            ) else { return }
            activeQrSession = nil
            try await Task.detached(priority: .userInitiated) {
                try SessionSecretStore.save(
                    sessionKey: res.sessionKey,
                    peerId: res.peerId,
                    deviceName: res.deviceName,
                    lastLanHost: res.remoteHost
                )
            }.value

            let stillShown = gen == qrGeneration && !qrCancelledByUser
            isPairing = false
            pairedPeerId = res.peerId
            pairedDeviceName = res.deviceName
            lastLanHost = res.remoteHost
            lastError = nil
            if stillShown {
                awaitingPostPairConnect = true
                qrPanel.showCompleted(deviceName: res.deviceName, sasCode: res.sasCode)
                schedulePostPairTimeout()
            }
            finishPairing(peerId: res.peerId, remoteHost: res.remoteHost)
            onChange?()
        } catch {
            guard gen == qrGeneration else { return }
            activeQrSession = nil
            isPairing = false
            if !qrCancelledByUser {
                let message = Self.qrMessage(for: error)
                lastError = message
                qrPanel.showError(message)
            }
            onChange?()
        }
    }

    /// Plain words for a QR session that ended without pairing (the raw error read
    /// "Conduit.ConduitError.Timeout").
    private static func qrMessage(for error: Error) -> String {
        switch error as? ConduitError {
        case .Timeout?:
            return "The QR code expired before the phone paired. Press Retry for a new one."
        case .PermissionDenied?, .Remote?:
            return "The phone refused the pairing. Scan the new code again with Conduit on the phone."
        case .Transport(let message)?:
            return "Pairing stopped: \(message)"
        default:
            return error.localizedDescription
        }
    }

    /// Shared post-pairing path for QR and code pairing:
    /// 1. credentials are already in `SessionSecretStore` (incl. `lastLanHost`);
    /// 2. push `remoteHost:27777` straight to the Rust client and restart LAN discovery;
    /// 3. rebuild the client and connect after a ~300 ms grace period, no click needed.
    private func finishPairing(peerId: String, remoteHost: String?) {
        let lanHost = remoteHost.flatMap { host -> String? in
            let clean = host.trimmingCharacters(in: .whitespacesAndNewlines)
            return LanEndpointHelpers.isAllowedPeerHost(clean, allowLoopback: false) ? clean : nil
        }
        if let lanHost {
            tunnel.setLanEndpoints([LanEndpoint(host: lanHost, port: TunnelModel.companionPort)])
        }
        onPairingCompleted?(peerId, lanHost)
        tunnel.connectAfterPairing(lanHost: lanHost)
    }

    /// Mirrors tunnel progress into the QR panel's completed state until the tunnel is up.
    func tunnelDidChange() {
        guard awaitingPostPairConnect else { return }
        switch tunnel.state {
        case .active:
            guard let route = tunnel.routeBadge else { return }
            qrPanel.updateConnection(.connected(route: route))
            awaitingPostPairConnect = false
            postPairTimeout?.cancel()
            postPairTimeout = nil
        default:
            if let err = tunnel.lastError, !err.isEmpty {
                qrPanel.updateConnection(.failed(err))
            }
        }
    }

    private func schedulePostPairTimeout() {
        postPairTimeout?.cancel()
        postPairTimeout = Task { [weak self] in
            try? await Task.sleep(for: .seconds(20))
            guard !Task.isCancelled, let self, self.awaitingPostPairConnect else { return }
            self.qrPanel.updateConnection(.failed(
                "Still connecting. Check the phone and Mac share a network and Local Network access is allowed."
            ))
        }
    }

    private func selectQrInterface(_ option: PairingInterfaceOption) {
        guard option.id != activeQrInterfaceId else { return }
        preferredQrInterfaceId = option.id
        retryQrPairing()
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
        guard !isPairing, !isUnpairing else { return }
        isUnpairing = true
        Task { [weak self] in
            guard let self else { return }
            // Ejects the Finder volume without blocking the main actor (F-23), before the client
            // and its WebDAV server are shut down.
            await self.onBeforeUnpair()
            self.tunnel.resetClient()
            let err: Error? = await Task.detached(priority: .userInitiated) {
                do {
                    try SessionSecretStore.unpair()
                    // F-59: the phone's app icons go with its pairing.
                    if let appSupport = FileManager.default.urls(for: .applicationSupportDirectory,
                                                                 in: .userDomainMask).first {
                        AppIconCache.removeAll(appSupport: appSupport)
                    }
                    return nil
                } catch {
                    return error
                }
            }.value
            self.isUnpairing = false
            if let err {
                self.lastError = err.localizedDescription
            } else {
                self.pairedPeerId = nil
                self.pairedDeviceName = nil
                self.lastLanHost = nil
                self.lastError = nil
            }
            self.onChange?()
        }
    }

    /// The name this Mac pairs under. `ProcessInfo.hostName` can block on a name lookup (F-60).
    nonisolated private static func pairingDeviceName() -> String {
        let name = ProcessInfo.processInfo.hostName
        return name.isEmpty ? "Mac" : name
    }

    /// Only ever runs against the resolved USB phone (`-s <serial>`): with no phone known it does
    /// nothing, so another adb device on the bus is never addressed (rule 2).
    nonisolated private static func runAdb(adbPath: String, args: [String]) async -> Bool {
        let selector = AdbTarget.shared.selector
        guard !selector.isEmpty else { return false }
        let out = await ProcessRunner.run(adbPath, selector + args, options: .init(timeout: 3))
        return out?.succeeded ?? false
    }
}

enum PairingControllerError: Error, LocalizedError {
    case emptyUri
    case alreadyInProgress
    case noAdb

    var errorDescription: String? {
        switch self {
        case .emptyUri:
            return "Enter a conduit://pair code."
        case .alreadyInProgress:
            return "A pairing attempt is already in progress."
        case .noAdb:
            return "adb was not found, so the phone on USB cannot be paired automatically."
        }
    }
}
