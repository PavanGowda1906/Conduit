import AppKit
import Combine
import ConduitHelpers
import Foundation
import os

/// The card on Home after a pairing (`PhoneReady`): sets the phone up as soon as adb reaches it, knows what came
/// of it, and keeps the card until it is closed, also after a restart.
@MainActor
final class PhoneReadyController: ObservableObject {
    private enum Step: String {
        /// adb has not reached the phone yet.
        case waits
        /// What needs no question was allowed, once: what the user takes away later stays away.
        case allowed
    }

    @Published private(set) var granted: [PhoneSetup.Grant: Bool] = [:]
    /// Something is being allowed, or the phone is asked for the first time.
    @Published private(set) var isBusy = false
    @Published private(set) var isAway = true
    /// The user has said yes to the grants that need one.
    @Published private(set) var asked = false
    /// What it says about itself.
    @Published private(set) var kind: PhoneKind?
    /// `StaysAllowed`; nil: nothing to offer on this phone.
    @Published private(set) var staysAllowed: Bool?
    /// The user asked for it, and it did not work.
    @Published private(set) var staysTrouble: StaysAllowed.Trouble?
    /// Asked for while the phone was busy with something else: done right after that.
    private var wantsToStay = false
    /// The open cards, by the phone's id.
    @Published private var steps: [String: String]

    private static let log = Logger(subsystem: "com.conduit.mac", category: "phoneReady")
    private static let key = DefaultsKey.phoneSetupCards.rawValue

    private let pairing: PairingController
    private let defaults: UserDefaults
    /// The phone all of this is about.
    private var about: String?
    /// The cable it was paired over, until the tunnel names the phone.
    private var cable: String?
    private var isAsking = false
    /// The user has said yes, and the phone has not answered that yet: adb may be busy or starting anew.
    private var hasYes = false
    private var notBefore = Date.distantPast
    private var subscription: AnyCancellable?

    init(pairing: PairingController, defaults: UserDefaults = .standard) {
        self.pairing = pairing
        self.defaults = defaults
        steps = defaults.dictionary(forKey: Self.key) as? [String: String] ?? [:]
        pairing.onNewPhone = { [weak self] peerId in
            self?.forget()
            self?.remember(peerId, .waits)
        }
        // Back from the phone, where something may have been allowed by hand.
        subscription = NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)
            .sink { [weak self] _ in self?.lookAgain() }
    }

    /// The phone in use, while its card is open.
    private var peer: String? { pairing.pairedPeerId.flatMap { steps[$0] == nil ? nil : $0 } }
    var isOpen: Bool { peer != nil }
    private var target: String? { AdbTarget.shared.streamingSerial ?? cable }

    func close() {
        if let peer { remember(peer, nil) }
    }

    /// The phone in use was just paired over this cable, and is being set up.
    func settingUp(over serial: String) {
        about = pairing.pairedPeerId
        cable = serial
        isAsking = true
        isBusy = true
        isAway = false
    }

    /// What came of it.
    func setUp(_ after: [PhoneSetup.Grant: Bool]) {
        guard let peer, peer == about else { return }
        answered(peer, PhoneSetup.Grant.automatic, after, nil)
        // Who made it, and whether a switch on it was in the way.
        if !after.isEmpty { run([]) }
    }

    /// Called every now and then while the card shows. As soon as adb reaches the phone: allows what needs no
    /// question, once, and looks at the rest.
    func goOn() {
        guard let peer else { return }
        if about != peer {
            forget()
            about = peer
        }
        if isAway != (target == nil) { isAway = target == nil }
        if isAway, hasYes, isBusy, !isAsking { isBusy = false }
        guard granted.isEmpty || hasYes, Date() >= notBefore else { return }
        run(hasYes ? PhoneSetup.Grant.allCases : steps[peer] == Step.waits.rawValue ? PhoneSetup.Grant.automatic : [])
    }

    func lookAgain() {
        if !granted.isEmpty { run([]) }
    }

    /// Everything missing, with those that need a yes: this click is it.
    func allowEverything() {
        hasYes = true
        isBusy = true
        run(PhoneSetup.Grant.allCases)
    }

    /// The offer "Keep this Mac allowed": only ever this click.
    func keepAllowed() {
        wantsToStay = true
        isBusy = true
        goOnKeeping()
    }

    private func goOnKeeping() {
        guard wantsToStay, !isAsking else { return }
        wantsToStay = false
        guard let peer, let serial = target, let adb = TunnelModel.locateADB() else {
            staysTrouble = .noAnswer
            isBusy = hasYes
            return
        }
        isAsking = true
        isBusy = true
        Task { [weak self] in
            let now = await Task.detached(priority: .userInitiated) {
                await PhoneSetupController.setStaysAllowed(true, adb: adb, serial: serial, allowBridge: true)
            }.value
            guard let self, self.peer == peer, self.about == peer else { return }
            self.isAsking = false
            self.isBusy = self.hasYes
            if let now { self.staysAllowed = now }
            self.staysTrouble = now == true ? nil : now == nil ? .noAnswer : .refused
            if self.hasYes { self.run(PhoneSetup.Grant.allCases) }
        }
    }

    private func run(_ wanted: [PhoneSetup.Grant]) {
        guard !isAsking, let peer, let serial = target, let adb = TunnelModel.locateADB() else { return }
        isAsking = true
        isBusy = hasYes || !wanted.isEmpty || granted.isEmpty
        Task { [weak self] in
            let (after, kind, stays) = await Task.detached(priority: .userInitiated) {
                let after = await PhoneSetupController.grant(wanted, adb: adb, serial: serial, allowBridge: true)
                return (after, await PhoneSetupController.kind(adb: adb, serial: serial, allowBridge: true),
                        await PhoneSetupController.staysAllowed(adb: adb, serial: serial, allowBridge: true))
            }.value
            // Not when another phone took its place meanwhile.
            guard let self, self.peer == peer, self.about == peer else { return }
            if !after.isEmpty { self.staysAllowed = stays }
            self.answered(peer, wanted, after, kind)
        }
    }

    private func answered(_ peer: String, _ wanted: [PhoneSetup.Grant], _ after: [PhoneSetup.Grant: Bool], _ kind: PhoneKind?) {
        defer { goOnKeeping() }
        isAsking = false
        isBusy = hasYes
        self.kind = kind ?? self.kind
        guard !after.isEmpty else {
            cable = nil
            notBefore = Date().addingTimeInterval(5)
            return
        }
        granted = after
        if wanted.contains(where: \.needsExplicitConsent) {
            asked = true
            hasYes = false
            isBusy = false
        }
        if !wanted.isEmpty {
            Self.log.info("phone setup: \(after.count { $0.value }, privacy: .public) of \(after.count, privacy: .public) in place")
            remember(peer, .allowed)
        }
        // Said while the phone was busy with something else.
        if hasYes { run(PhoneSetup.Grant.allCases) }
    }

    private func forget() {
        about = nil
        cable = nil
        granted = [:]
        isAsking = false
        isBusy = false
        hasYes = false
        kind = nil
        staysAllowed = nil
        staysTrouble = nil
        wantsToStay = false
        asked = false
        notBefore = .distantPast
    }

    private func remember(_ peer: String, _ step: Step?) {
        guard steps[peer] != step?.rawValue else { return }
        steps[peer] = step?.rawValue
        defaults.set(steps, forKey: Self.key)
    }
}
