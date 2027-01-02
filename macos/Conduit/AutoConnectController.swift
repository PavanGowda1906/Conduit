import AppKit
import ConduitHelpers
import Foundation
import ServiceManagement
import os

/// Makes the Mac and the phone behave like one device, with nothing to set up:
/// - **Open at Login**: the first launch from an installed bundle registers Conduit as a login
///   item (`LoginItemPolicy`); after that only the user's own choice counts.
/// - **Zero-click USB pairing** (`UsbAutoPairPolicy`): plugging in an adb-authorized phone that
///   runs the companion pairs an unpaired Mac, and re-pairs a Mac whose key the phone rejects.
///   While no tunnel client exists, a standalone `adb track-devices` watcher finds the phone
///   (a client needs a key, so it cannot watch for the first plug-in).
/// Nothing here opens a window: a successful pairing shows one non-activating toast.
@MainActor
final class AutoConnectController: ObservableObject {
    @Published private(set) var launchAtLogin = false
    /// macOS wants the user to approve the login item in System Settings › Login Items.
    @Published private(set) var launchAtLoginNeedsApproval = false
    @Published private(set) var autoPairOverUsb: Bool
    /// Last zero-click pairing, for Settings ("Paired with V2437 over USB").
    @Published private(set) var lastAutoPairSummary: String?
    /// What the phone on the cable still needs, while this Mac has none (`FirstSteps`).
    @Published private(set) var newPhone: NewUsbPhone = .unknown
    /// Why the phone on the cable is not being paired by itself; nil while it is.
    @Published private(set) var pairingWaits: String?
    /// It can't be paired before somebody types its PIN: it was restarted.
    @Published private(set) var waitsForPin = false
    @Published private(set) var hasAdb = true
    /// The phone in use was paired over this cable and is being set up.
    var onSettingUp: ((_ serial: String) -> Void)?
    /// What the phone allows after that; empty when it is gone.
    var onSetUp: (([PhoneSetup.Grant: Bool]) -> Void)?

    private static let log = Logger(subsystem: "com.conduit.mac", category: "autoconnect")

    private let tunnel: TunnelModel
    private let pairing: PairingController
    private let defaults: UserDefaults
    private var policy = UsbAutoPairPolicy()
    private var watcher: UsbPhoneWatcher?
    private var watcherSubscription: FfiSubscription?
    private var newPhoneSubscription: FfiSubscription?
    private var pairingProblem: String?
    /// The phone the standalone watcher reports (only while there is no tunnel client).
    private var standaloneSerial: String?
    private var attemptTask: Task<Void, Never>?
    private var retryTask: Task<Void, Never>?
    private var pinTask: Task<Void, Never>?
    /// The phone whose app is being put on anew, and the pairing that went with the old one.
    private var replaced: (serial: String, peerId: String)?
    private var toast: HandoffToastPanel?

    init(tunnel: TunnelModel, pairing: PairingController, defaults: UserDefaults = .standard) {
        self.tunnel = tunnel
        self.pairing = pairing
        self.defaults = defaults
        autoPairOverUsb = defaults.object(forKey: DefaultsKey.autoPairOverUsb.rawValue) as? Bool ?? true
    }

    func start() {
        applyLoginItemOnLaunch()
        evaluate()
    }

    /// Kills the standalone adb watcher; call from `applicationWillTerminate`.
    func stop() {
        stopWatcher()
        retryTask?.cancel()
        retryTask = nil
    }

    func setAutoPairOverUsb(_ on: Bool) {
        guard on != autoPairOverUsb else { return }
        autoPairOverUsb = on
        defaults.set(on, forKey: DefaultsKey.autoPairOverUsb.rawValue)
        evaluate()
    }

    // MARK: Zero-click USB pairing

    /// Unpair is "Forget This Device": the phone on the cable now is not paired again until it
    /// is unplugged and plugged back in. Call before the client is torn down (its serial is known).
    func userWillUnpair() {
        policy.userUnpaired(serial: AdbTarget.shared.serial)
        lastAutoPairSummary = "Unpaired. Unplug and plug the phone in again to pair it automatically."
    }

    /// The same for a phone that is not in use: only when it is the one on the cable.
    func userWillUnpair(other peerId: String) {
        guard SessionSecretStore.roster.owner(of: tunnel.cable) == .stored(peerId) else { return }
        policy.userUnpaired(serial: tunnel.cable.serial)
    }

    /// The button in the guide: pairs the phone on the cable even if Conduit would leave it alone.
    func pairNow() {
        guard !pairing.isPaired else { return }
        policy.userAsked()
        pairingProblem = nil
        evaluate(asked: true)
    }

    /// Starts the watch afresh: every phone is asked once more whether it has the app.
    func lookAgain() {
        guard !tunnel.hasClient, attemptTask == nil else { return }
        stopWatcher()
        evaluate()
    }

    /// Call on every tunnel or pairing change. Cheap: no I/O unless an attempt starts.
    func evaluate() { evaluate(asked: false) }

    private func evaluate(asked: Bool) {
        defer { updatePairingWaits() }
        // Runs whenever there is no pairing, even with auto-pairing off: code pairing needs the
        // phone's serial for its `adb -s ... forward`.
        let wantWatcher = pairing.isMetadataLoaded && !pairing.isPaired && !tunnel.hasClient
        if wantWatcher { startWatcherIfNeeded() } else { stopWatcher() }
        guard pairing.isMetadataLoaded else { return }

        let serial: String? = tunnel.hasClient ? tunnel.cable.serial : standaloneSerial
        let owner = tunnel.hasClient ? SessionSecretStore.roster.owner(of: tunnel.cable) : .undecided
        let now = Date()
        guard let trigger = policy.trigger(
            enabled: autoPairOverUsb || asked,
            serial: serial,
            owner: owner,
            isPaired: pairing.isPaired,
            keyRejected: tunnel.connectionProblem == .authRejected,
            busy: pairing.isBusy || attemptTask != nil || waitsForPin,
            now: now
        ), let serial else {
            scheduleRetry(after: policy.nextAttemptAt.timeIntervalSince(now))
            return
        }
        Self.log.info("usb auto-pair: \(String(describing: trigger), privacy: .public)")
        pairingProblem = nil
        attempt(serial)
    }

    private func attempt(_ serial: String) {
        let old = replaced?.serial == serial ? replaced?.peerId : nil
        attemptTask = Task { [weak self] in
            guard let self else { return }
            let result = await self.pairing.autoPairOverUsb(serial: serial, replacing: old)
            self.attemptTask = nil
            switch result {
            case .success(let (name, nowInUse)):
                self.policy.finished(.paired, serial: serial, now: Date())
                Self.log.info("usb auto-pair: paired")
                self.lastAutoPairSummary = "Paired with \(name.isEmpty ? "your phone" : name) over USB"
                self.showPairedToast(name: name, nowInUse: nowInUse)
                self.setUpPhone(serial: serial, name: name, isInUse: nowInUse)
            case .failure(let error):
                let outcome = UsbAutoPairPolicy.outcome(errorReason: Self.reason(error))
                self.policy.finished(outcome, serial: serial, now: Date())
                self.pairingProblem = FirstSteps.pairingProblem(reason: Self.reason(error), triesAgain: !self.policy.isLeftAlone(serial))
                Self.log.notice("usb auto-pair: \(String(describing: outcome), privacy: .public)")
                // Before its first PIN Android hides the app, which then looks like one that is too old.
                if outcome == .failed || outcome == .unsupported, !self.pairing.isPaired { self.waitForPin(serial: serial) }
            }
            self.evaluate()
        }
    }

    /// The app on the phone in use is about to be replaced (`PhoneAppUpdateController`): however that phone is paired next,
    /// it is the same one.
    func willReplace(serial: String, peerId: String) { replaced = (serial, peerId) }

    /// The new app is on the phone. True once it is paired. A phone that just got it may need a second try.
    func pairReplaced(serial: String) async -> Bool {
        guard let old = replaced?.peerId else { return false }
        for wait in [0, 3, 8] {
            try? await Task.sleep(for: .seconds(wait))
            // It may have been noticed and paired by itself meanwhile.
            if attemptTask == nil, pairing.pairedPeerId == old { attempt(serial) }
            await attemptTask?.value
            if let now = pairing.pairedPeerId, now != old {
                replaced = nil
                return true
            }
        }
        return false
    }

    /// The phone did not pair. If it only waits for its PIN, Conduit pairs it as soon as that was typed.
    private func waitForPin(serial: String) {
        pinTask?.cancel()
        pinTask = Task { [weak self] in
            var hasWaited = false
            while !Task.isCancelled, self?.standaloneSerial == serial {
                let answer = try? await PhoneShell.run(serial: serial, PhoneShellCommand.userState)
                guard !Task.isCancelled, let self, self.standaloneSerial == serial else { return }
                if let answer, !FirstSteps.waitsForPin(answer: answer) { break }
                if answer != nil {
                    hasWaited = true
                    if !self.waitsForPin { self.waitsForPin = true }
                } else if !hasWaited {
                    return
                }
                try? await Task.sleep(for: .seconds(2))
            }
            guard hasWaited, !Task.isCancelled, let self, self.standaloneSerial == serial else { return }
            Self.log.info("usb auto-pair: the phone was opened")
            self.waitsForPin = false
            self.policy.userAsked()
            self.pairingProblem = nil
            self.evaluate()
        }
    }

    /// After a zero-click pairing (a trust event), grants what the phone would otherwise send the
    /// user into Settings for, reading each back (`PhoneSetup`). Runs once per such pairing, so a
    /// permission the user revokes later stays revoked.
    private func setUpPhone(serial: String, name: String, isInUse: Bool) {
        guard let adb = TunnelModel.locateADB() else { return }
        if isInUse {
            tunnel.justPairedOverUsb()
            onSettingUp?(serial)
        }
        Task { [weak self] in
            let after = await Task.detached(priority: .utility) {
                await PhoneSetupController.grant(PhoneSetup.Grant.automatic, adb: adb, serial: serial, allowBridge: false)
            }.value
            guard let self else { return }
            if isInUse { self.onSetUp?(after) }
            let missing = PhoneSetup.Grant.automatic.filter { after[$0] == false }
            Self.log.info("phone setup: \(missing.count, privacy: .public) refused, \(after.count, privacy: .public) known")
            // Unplugged meanwhile: paired all the same, and nothing is known about the rest.
            guard !after.isEmpty else { return }
            let phone = name.isEmpty ? "your phone" : name
            self.lastAutoPairSummary = missing.isEmpty
                ? "Paired with \(phone) over USB and set it up"
                : "Paired with \(phone). Still needs on the phone: \(missing.map(\.rawValue).joined(separator: ", "))"
        }
    }

    private static func reason(_ error: Error) -> String? {
        switch error as? ConduitError {
        case .PermissionDenied(let reason)?, .InvalidArgument(let reason)?: return reason
        default: return nil
        }
    }

    private func scheduleRetry(after seconds: TimeInterval) {
        retryTask?.cancel()
        retryTask = nil
        guard seconds > 0, seconds.isFinite, seconds < 3600 else { return }
        retryTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(seconds + 0.1))
            guard !Task.isCancelled else { return }
            self?.retryTask = nil
            self?.evaluate()
        }
    }

    private func updatePairingWaits() {
        var why = pairingProblem
        if let serial = standaloneSerial, attemptTask == nil, why == nil {
            if policy.isLeftAlone(serial) {
                why = "You unpaired this phone, so Conduit leaves it alone until you say so."
            } else if !autoPairOverUsb {
                why = "Pairing by itself is off in Settings."
            }
        }
        if attemptTask != nil { why = nil }
        if pairingWaits != why { pairingWaits = why }
    }

    private func startWatcherIfNeeded() {
        guard watcher == nil else { return }
        let adb = TunnelModel.locateADB()
        if hasAdb != (adb != nil) { hasAdb = adb != nil }
        guard let adb else { return }
        guard let w = try? UsbPhoneWatcher(adbPath: adb) else { return }
        watcher = w
        watcherSubscription = FfiSubscription(
            FfiStream<UsbPhonePresence>(),
            subscribe: { w.subscribe(listener: $0).cancel },
            handle: { [weak self] presence in self?.applyStandalonePresence(presence) }
        )
        newPhoneSubscription = FfiSubscription(
            FfiStream<NewUsbPhone>(),
            subscribe: { w.subscribeNewPhone(listener: $0).cancel },
            handle: { [weak self] phone in
                guard let self, phone != self.newPhone else { return }
                self.newPhone = phone
            }
        )
    }

    private func stopWatcher() {
        guard watcher != nil else { return }
        watcherSubscription?.cancel()
        watcherSubscription = nil
        newPhoneSubscription?.cancel()
        newPhoneSubscription = nil
        watcher?.stop()
        watcher = nil
        standaloneSerial = nil
        forgetPin()
    }

    private func forgetPin() {
        pinTask?.cancel()
        pinTask = nil
        if waitsForPin { waitsForPin = false }
    }

    private func applyStandalonePresence(_ presence: UsbPhonePresence) {
        guard presence.state != .unknown, !tunnel.hasClient else { return }
        let serial = presence.state == .present ? presence.serial : nil
        guard serial != standaloneSerial else { return }
        standaloneSerial = serial
        forgetPin()
        pairingProblem = nil
        // Code pairing (`adb forward`) addresses the same phone, never "the only device".
        AdbTarget.shared.serial = serial
        evaluate()
    }

    private func showPairedToast(name: String, nowInUse: Bool) {
        toast?.dismiss()
        let panel = HandoffToastPanel(
            icon: "usb",
            title: "Paired with \(name.isEmpty ? "your phone" : name)",
            detail: nowInUse
                ? "It reconnects by itself over USB or Wi-Fi from now on."
                : "Your other phone stays in use. Switch phones in Settings."
        )
        toast = panel
        panel.show(autoDismiss: 6)
    }

    // MARK: Open at Login

    /// Installed copies only (`/Applications`, `~/Applications`): a build run from DerivedData
    /// must not become the login item.
    private static var isInstalledBundle: Bool {
        let path = Bundle.main.bundleURL.standardizedFileURL.path
        return path.hasPrefix("/Applications/") || path.hasPrefix(NSHomeDirectory() + "/Applications/")
    }

    private func applyLoginItemOnLaunch() {
        refreshLoginItem()
        let decided = defaults.bool(forKey: DefaultsKey.loginItemDecided.rawValue)
        guard Self.isInstalledBundle else { return }
        defaults.set(true, forKey: DefaultsKey.loginItemDecided.rawValue)
        guard LoginItemPolicy.shouldRegisterOnLaunch(alreadyDecided: decided, isRegistered: launchAtLogin) else { return }
        setLaunchAtLogin(true)
    }

    func setLaunchAtLogin(_ on: Bool) {
        defaults.set(true, forKey: DefaultsKey.loginItemDecided.rawValue)
        Task { [weak self] in
            let failure: String? = await Task.detached(priority: .utility) {
                do {
                    if on { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() }
                    return nil
                } catch {
                    return error.localizedDescription
                }
            }.value
            if let failure { Self.log.notice("login item: \(failure, privacy: .public)") }
            self?.refreshLoginItem()
        }
    }

    private func refreshLoginItem() {
        let status = SMAppService.mainApp.status
        launchAtLogin = status == .enabled
        launchAtLoginNeedsApproval = status == .requiresApproval
    }
}
