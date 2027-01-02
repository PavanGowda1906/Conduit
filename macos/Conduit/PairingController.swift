import AppKit
import ConduitHelpers
import Foundation

/// Coordinates out-of-band pairing (`conduit://pair?...`), Keychain storage via
/// `SessionSecretStore`, and clean `TunnelModel` reconnection / unpairing.
/// All Rust FFI, ADB forwarding, and Keychain calls run off the main actor.
@MainActor
final class PairingController: ObservableObject {
    @Published private(set) var isPairing = false
    /// A code is on this screen and the phone has to scan it; false while it pairs over the cable or with a typed code.
    private(set) var waitsForScan = false
    @Published private(set) var pairedPeerId: String?
    @Published private(set) var pairedDeviceName: String?
    @Published private(set) var lastError: String?
    @Published private(set) var lastLanHost: String?
    /// The stored pairing has been read once; until then `isPaired` means nothing.
    @Published private(set) var isMetadataLoaded = false
    /// Reading it takes so long that macOS must be asking for the login password (a new build's first
    /// start).
    @Published private(set) var isWaitingForKeychain = false
    /// Every paired phone, the one in use included.
    @Published private(set) var phones: [PairedPhone] = []
    /// Another phone is being taken into use.
    @Published private(set) var isSwitching = false
    /// Ends what runs on the phone in use, and hands its place to another one. Set by the app.
    var handover: Handover?
    /// A phone that is not in use is about to be unpaired.
    var onWillUnpairOther: ((String) -> Void)?

    struct Handover {
        /// Nil: the user stays, or something on the phone will not end.
        /// `quietly`: without a question or a message; nil when either would be needed.
        let leave: @MainActor (_ quietly: Bool) async -> WirelessArm?
        let enter: @MainActor (WirelessArm?) -> Void
    }

    var otherPhones: [PairedPhone] { phones.filter { $0.peerId != pairedPeerId } }

    var isPaired: Bool { pairedPeerId != nil }
    var onChange: (() -> Void)?
    /// Fired the instant credentials are stored, before the tunnel reconnects. `remoteHost` is the
    /// phone's LAN address when pairing ran over the network (nil for USB-forwarded codes).
    var onPairingCompleted: ((_ peerId: String, _ remoteHost: String?) -> Void)?
    var onRequestPairViaCode: (() -> Void)?
    /// A phone was paired, in whatever way; it need not be the one in use.
    var onNewPhone: ((_ peerId: String) -> Void)?

    private let tunnel: TunnelModel
    /// Runs before the client is torn down on Unpair; awaited, so the Finder volume is ejected
    /// (off the main actor) while the WebDAV server still answers (F-23).
    private let onBeforeUnpair: @MainActor () async -> Void
    /// True while an Unpair is tearing down; blocks a second Unpair and new pairing attempts.
    @Published private(set) var isUnpairing = false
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
    /// The paired phone "Pair Again" was pressed on: a phone with its name is asked about first.
    private var pairingAgain: String?
    /// The phone that was just paired by QR.
    private var awaitedPeerId: String?

    init(tunnel: TunnelModel, onBeforeUnpair: @escaping @MainActor () async -> Void = {}) {
        self.tunnel = tunnel
        self.onBeforeUnpair = onBeforeUnpair
        refreshMetadata()
    }

    func refreshMetadata() {
        if !isMetadataLoaded {
            Task { [weak self] in
                try? await Task.sleep(nanoseconds: 2_000_000_000)
                guard let self, !self.isMetadataLoaded else { return }
                self.isWaitingForKeychain = true
            }
        }
        Task { [weak self] in
            let creds = await Task.detached(priority: .utility) {
                try? SessionSecretStore.loadCredentials()
            }.value
            guard let self else { return }
            self.pairedPeerId = creds?.peerId
            self.pairedDeviceName = creds?.deviceName
            self.lastLanHost = creds?.lastLanHost
            self.isMetadataLoaded = true
            if self.isWaitingForKeychain { self.isWaitingForKeychain = false }
            self.reloadPhones()
            self.onChange?()
        }
    }

    private func reloadPhones() {
        let now = SessionSecretStore.roster.phones
        if now != phones { phones = now }
        if let label = SessionSecretStore.roster.label(pairedPeerId), label != pairedDeviceName { pairedDeviceName = label }
    }

    /// What the app calls a paired phone (the user's own name first).
    func name(of peerId: String) -> String { SessionSecretStore.roster.label(peerId) ?? "Phone" }

    /// The user's own name for a phone. UserDefaults only: the Keychain is not touched.
    func rename(_ peerId: String, to name: String) {
        guard SessionSecretStore.updateRoster({ $0.rename(peerId, to: name) }) else { return }
        reloadPhones()
        onChange?()
    }

    // MARK: Several phones

    /// The phone in use proved over the cable that `serial` is its own.
    func cableProven(serial: String) {
        guard let peerId = pairedPeerId,
              SessionSecretStore.updateRoster({ $0.proveSerial(serial, for: peerId) }) else { return }
        reloadPhones()
        tunnel.updateUsbRule()
    }

    /// The phone in use reported its own serial over its bridge.
    func serialReported(_ serial: String) {
        guard let peerId = pairedPeerId,
              SessionSecretStore.updateRoster({ $0.reportedSerial(serial, for: peerId) }) else { return }
        reloadPhones()
        tunnel.updateUsbRule()
    }

    func phoneSeen() {
        linkedPeer = pairedPeerId
        noteLinkedPhone()
    }

    /// The link ended: until now it was here. Not `pairedPeerId`, which may be the next phone already.
    func phoneLeft() {
        noteLinkedPhone()
        linkedPeer = nil
    }

    private var linkedPeer: String?

    private func noteLinkedPhone() {
        guard let linkedPeer else { return }
        SessionSecretStore.updateRoster { $0.seen(linkedPeer, at: Date()) }
        reloadPhones()
    }

    /// Takes another paired phone into use. The one in use stays paired.
    /// `quietly`: not when something on the phone in use would have to be ended first.
    @discardableResult
    func switchPhone(to peerId: String, quietly: Bool = false) async -> Bool {
        guard peerId != pairedPeerId, !isSwitching, !isUnpairing, !isPairing,
              let handover, phones.contains(where: { $0.peerId == peerId }) else { return false }
        isSwitching = true
        onChange?()
        defer {
            isSwitching = false
            onChange?()
        }
        let old = pairedPeerId
        guard let arm = await handover.leave(quietly) else { return false }
        let loaded: Result<PairedPhone, Error> = await Task.detached(priority: .userInitiated) {
            Result {
                if let old { SessionSecretStore.updateRoster { $0.setWireless(arm, for: old) } }
                return try SessionSecretStore.activate(peerId)
            }
        }.value
        switch loaded {
        case .success(let phone):
            lastError = nil
            enter(phone)
            return true
        case .failure(let error):
            // Nothing was changed: back to the phone that was left.
            lastError = error.localizedDescription
            handover.enter(arm)
            if let old { finishPairing(peerId: old, remoteHost: lastLanHost) }
            return false
        }
    }

    /// `phone` is the one in use now (its key is loaded): connects to it.
    private func enter(_ phone: PairedPhone) {
        pairedPeerId = phone.peerId
        pairedDeviceName = name(of: phone.peerId)
        lastLanHost = phone.lastLanHost
        reloadPhones()
        // First the old phone's client: what is known about the new phone must not act on it.
        tunnel.resetClient()
        handover?.enter(phone.wireless)
        finishPairing(peerId: phone.peerId, remoteHost: phone.lastLanHost)
    }

    /// After a pairing: a phone with the same name may be this one, paired before under another
    /// identity (its app was reinstalled). Only the user knows. True when it was the phone in use:
    /// this one took its place and connects.
    private func askWhetherSame(_ peerId: String) async -> Bool {
        let again = pairingAgain
        pairingAgain = nil
        guard let old = SessionSecretStore.roster.likelySame(as: peerId, again: again) else { return false }
        let oldName = name(of: old.peerId)
        activateForDialog()
        let alert = NSAlert()
        alert.messageText = "Is This the Same \"\(oldName)\"?"
        alert.informativeText = "A phone with that name is already paired. If this is the same phone, its old entry is removed."
        alert.addButton(withTitle: "Same Phone")
        alert.addButton(withTitle: "Another Phone")
        guard await Dialogs.ask(alert) == .alertFirstButtonReturn else { return false }
        return await takeOver(old.peerId, by: peerId)
    }

    /// The two are one phone, and the newer pairing is the one it knows. True when it is the phone in use.
    private func takeOver(_ old: String, by peerId: String) async -> Bool {
        // One of them may have been unpaired meanwhile.
        let now = SessionSecretStore.roster
        guard now.phone(old) != nil, now.phone(peerId) != nil else { return false }
        let tookOver = old == pairedPeerId
        let result: Result<PairedPhone?, Error> = await Task.detached(priority: .userInitiated) {
            Result {
                try SessionSecretStore.merge(old: old, into: peerId)
                return tookOver ? try SessionSecretStore.activate(peerId) : nil
            }
        }.value
        reloadPhones()
        switch result {
        case .success(let phone?):
            // The same phone: its Wi-Fi arm state stays as it is.
            pairedPeerId = phone.peerId
            pairedDeviceName = name(of: phone.peerId)
            finishPairing(peerId: phone.peerId, remoteHost: phone.lastLanHost)
            onChange?()
            return true
        case .success(nil):
            return false
        case .failure(let error):
            lastError = error.localizedDescription
            return false
        }
    }

    private func activateForDialog() {
        if #available(macOS 14.0, *) {
            NSApp.activate()
        } else {
            NSApp.activate(ignoringOtherApps: true)
        }
    }

    /// A pairing the user asked for (QR, code) was stored. The first phone and a new key for the
    /// phone in use connect right away; any other phone is switched to.
    private func pairedByUser(peerId: String, name: String, lanHost: String?, nowInUse: Bool) {
        lastError = nil
        reloadPhones()
        onNewPhone?(peerId)
        guard !nowInUse else {
            pairedPeerId = peerId
            pairedDeviceName = self.name(of: peerId)
            lastLanHost = lanHost
            finishPairing(peerId: peerId, remoteHost: lanHost)
            tunnel.updateUsbRule()
            Task { _ = await askWhetherSame(peerId) }
            return
        }
        Task {
            if await askWhetherSame(peerId) { return }
            if await switchPhone(to: peerId) {
                // The windows of the other phone took their time to close: count from here.
                if awaitingPostPairConnect { schedulePostPairTimeout() }
                return
            }
            tunnel.updateUsbRule()
            guard awaitingPostPairConnect else { return }
            stopAwaitingConnect()
            qrPanel.updateConnection(.failed("Paired. Your other phone stays in use. Switch phones in Settings."))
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

        waitsForScan = false
        isPairing = true
        lastError = nil
        onChange?()

        let adbPath = TunnelModel.locateADB()
        // The code may come from another phone than the one in use: the one on the cable.
        let cableSerial = AdbTarget.shared.serial ?? tunnel.cable.serial

        let current = pairedPeerId
        let result: Result<(creds: PairedCredentials, lastLanHost: String?, nowInUse: Bool), Error> = await Task.detached(priority: .userInitiated) {
            var forwardedPort: UInt16?
            let outcome: Result<(creds: PairedCredentials, lastLanHost: String?, nowInUse: Bool), Error>
            do {
                let parsed = try parsePairingUri(uri: trimmed)
                if parsed.host == "127.0.0.1", let adbPath, let cableSerial,
                   await Self.runAdb(adbPath: adbPath, serial: cableSerial, args: ["forward", "tcp:\(parsed.port)", "tcp:\(parsed.port)"]) {
                    forwardedPort = parsed.port
                }
                // F-60: `hostName` may do a blocking name lookup: never on the main actor.
                let creds = try await pairFromUri(uri: trimmed, hostName: Self.pairingDeviceName())
                let lanHost = parsed.host == "127.0.0.1" ? nil : parsed.host
                let nowInUse = try SessionSecretStore.save(
                    sessionKey: creds.sessionKey,
                    peerId: creds.peerId,
                    deviceName: creds.deviceName,
                    lastLanHost: lanHost,
                    inUse: current == nil || current == creds.peerId
                )
                outcome = .success((creds, lanHost, nowInUse))
            } catch {
                outcome = .failure(error)
            }
            if let port = forwardedPort, let adbPath, let cableSerial {
                _ = await Self.runAdb(adbPath: adbPath, serial: cableSerial, args: ["forward", "--remove", "tcp:\(port)"])
            }
            return outcome
        }.value

        isPairing = false
        switch result {
        case .success(let outcome):
            pairedByUser(peerId: outcome.creds.peerId, name: outcome.creds.deviceName,
                         lanHost: outcome.lastLanHost, nowInUse: outcome.nowInUse)
            onChange?()
            return .success(outcome.creds)
        case .failure(let error):
            lastError = error.localizedDescription
            onChange?()
            return .failure(error)
        }
    }

    /// True while QR or code pairing is open or running: USB auto-pairing waits.
    var isBusy: Bool { isPairing || isUnpairing || isSwitching || qrPanel.isVisible }

    /// Zero-click pairing with the Conduit phone on USB `serial` (`UsbAutoPairPolicy`): no panel
    /// and no confirm, because the adb-authorized cable is the user's consent and the phone shows
    /// a notice. Keychain and adb work run off the main actor. The first phone, and a new key for
    /// the phone in use, reconnect as after any pairing; any other phone is only added, so
    /// plugging one in never takes the Mac away from the phone in use. Failures are returned, not
    /// shown: the caller retries quietly.
    func autoPairOverUsb(serial: String, replacing old: String? = nil) async -> Result<(name: String, nowInUse: Bool), Error> {
        guard !isBusy else { return .failure(PairingControllerError.alreadyInProgress) }
        guard let adbPath = TunnelModel.locateADB() else { return .failure(PairingControllerError.noAdb) }
        waitsForScan = false
        isPairing = true
        onChange?()
        let result: Result<(PairedCredentials, Bool), Error> = await Task.detached(priority: .userInitiated) {
            do {
                let creds = try await pairOverUsb(adbPath: adbPath, serial: serial, hostName: Self.pairingDeviceName())
                let nowInUse = try SessionSecretStore.save(
                    sessionKey: creds.sessionKey,
                    peerId: creds.peerId,
                    deviceName: creds.deviceName,
                    lastLanHost: nil,
                    usbSerial: serial,
                    inUse: false
                )
                return .success((creds, nowInUse))
            } catch {
                return .failure(error)
            }
        }.value
        isPairing = false
        switch result {
        case .success(let (creds, nowInUse)):
            lastError = nil
            reloadPhones()
            onNewPhone?(creds.peerId)
            if nowInUse {
                pairedPeerId = creds.peerId
                pairedDeviceName = name(of: creds.peerId)
                lastLanHost = nil
                finishPairing(peerId: creds.peerId, remoteHost: nil)
            }
            tunnel.updateUsbRule()
            onChange?()
            let tookOver: Bool
            if let old, !nowInUse {
                tookOver = await takeOver(old, by: creds.peerId)
            } else {
                tookOver = nowInUse ? false : await askWhetherSame(creds.peerId)
            }
            return .success((creds.deviceName, nowInUse || tookOver))
        case .failure(let error):
            onChange?()
            return .failure(error)
        }
    }

    /// Opens the QR panel, or focuses it if a pairing window is already showing. A phone that is
    /// already paired stays paired: the new one is added and taken into use.
    /// `again`: the entry "Pair Again" was pressed on.
    func presentQrPairing(again: String? = nil) {
        pairingAgain = again
        if qrPanel.isVisible {
            qrPanel.bringToFront()
            return
        }
        guard !isUnpairing, !isSwitching else { return }
        startQrPairing()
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

        waitsForScan = true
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
            let current = pairedPeerId
            let nowInUse = try await Task.detached(priority: .userInitiated) {
                try SessionSecretStore.save(
                    sessionKey: res.sessionKey,
                    peerId: res.peerId,
                    deviceName: res.deviceName,
                    lastLanHost: res.remoteHost,
                    inUse: current == nil || current == res.peerId
                )
            }.value

            let stillShown = gen == qrGeneration && !qrCancelledByUser
            isPairing = false
            if stillShown {
                awaitingPostPairConnect = true
                awaitedPeerId = res.peerId
                qrPanel.showCompleted(deviceName: res.deviceName, sasCode: res.sasCode)
                schedulePostPairTimeout()
            }
            pairedByUser(peerId: res.peerId, name: res.deviceName, lanHost: res.remoteHost, nowInUse: nowInUse)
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
        // Until the new phone is the one in use, the tunnel still shows the other one.
        guard awaitingPostPairConnect, !isSwitching, awaitedPeerId == pairedPeerId else { return }
        switch tunnel.state {
        case .active:
            guard let route = tunnel.routeBadge else { return }
            qrPanel.updateConnection(.connected(route: route))
            stopAwaitingConnect()
        default:
            if let err = tunnel.lastError, !err.isEmpty {
                qrPanel.updateConnection(.failed(err))
            }
        }
    }

    private func stopAwaitingConnect() {
        awaitingPostPairConnect = false
        awaitedPeerId = nil
        postPairTimeout?.cancel()
        postPairTimeout = nil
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
        pairingAgain = nil
        qrCancelledByUser = true
        qrGeneration &+= 1
        activeQrSession?.cancel()
        activeQrSession = nil
        isPairing = false
        onChange?()
    }

    /// Unpairs the phone in use. With other phones paired, the one seen last takes its place.
    func unpair() {
        cancelQrPairing()
        qrPanel.dismiss()
        guard !isPairing, !isUnpairing, !isSwitching, let peerId = pairedPeerId else { return }
        isUnpairing = true
        Task { [weak self] in
            guard let self else { return }
            // Ejects the Finder volume without blocking the main actor (F-23), before the client
            // and its WebDAV server are shut down.
            await self.onBeforeUnpair()
            self.tunnel.resetClient()
            let result: Result<PairedPhone?, Error> = await Self.removePairing(peerId, inUse: true)
            self.isUnpairing = false
            switch result {
            case .failure(let err):
                self.lastError = err.localizedDescription
            case .success(let next?):
                self.lastError = nil
                self.enter(next)
            case .success(nil):
                self.pairedPeerId = nil
                self.pairedDeviceName = nil
                self.lastLanHost = nil
                self.lastError = nil
            }
            self.reloadPhones()
            self.onChange?()
        }
    }

    /// Unpairs that phone, in use or not. For questions: Conduit may have switched while one was open.
    func unpair(_ peerId: String) {
        if peerId == pairedPeerId { unpair() } else if phones.contains(where: { $0.peerId == peerId }) { unpair(other: peerId) }
    }

    /// Unpairs a phone that is not in use: only its key and its entry go.
    func unpair(other peerId: String) {
        guard peerId != pairedPeerId, !isUnpairing, !isSwitching else { return }
        onWillUnpairOther?(peerId)
        Task { [weak self] in
            let result = await Self.removePairing(peerId, inUse: false)
            guard let self else { return }
            if case .failure(let err) = result { self.lastError = err.localizedDescription }
            self.reloadPhones()
            self.tunnel.updateUsbRule()
            self.onChange?()
        }
    }

    nonisolated private static func removePairing(_ peerId: String, inUse: Bool) async -> Result<PairedPhone?, Error> {
        await Task.detached(priority: .userInitiated) {
            Result {
                let next = try SessionSecretStore.unpair(peerId)
                // F-59: the phone's app icons go with its pairing. The cache is shared by all
                // phones and fills again by itself when one connects.
                if inUse, let appSupport = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first {
                    AppIconCache.removeAll(appSupport: appSupport)
                }
                return next
            }
        }.value
    }

    /// The name this Mac pairs under. `ProcessInfo.hostName` can block on a name lookup (F-60).
    nonisolated private static func pairingDeviceName() -> String {
        let name = ProcessInfo.processInfo.hostName
        return name.isEmpty ? "Mac" : name
    }

    /// `serial` comes from the cable watcher, which only reports phones that have Conduit, so
    /// another adb device on the bus is never addressed (rule 2).
    nonisolated private static func runAdb(adbPath: String, serial: String, args: [String]) async -> Bool {
        guard !serial.isEmpty else { return false }
        let out = await ProcessRunner.run(adbPath, ["-s", serial] + args, options: .init(timeout: 3))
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
