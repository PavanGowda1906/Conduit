import Foundation
import Testing
@testable import ConduitHelpers

@Suite struct UsbAutoPairPolicyTests {
    private let t0 = Date(timeIntervalSince1970: 1_000_000)

    @Test func pairsAnUnpairedMacOnceWhenThePhoneIsPluggedIn() {
        var p = UsbAutoPairPolicy()
        #expect(p.trigger(enabled: true, serial: nil, owner: .undecided, isPaired: false, keyRejected: false, busy: false, now: t0) == nil)
        #expect(p.trigger(enabled: true, serial: "PHONE1", owner: .undecided, isPaired: false, keyRejected: false, busy: false, now: t0) == .firstPairing)
        // In flight: no second attempt.
        #expect(p.trigger(enabled: true, serial: "PHONE1", owner: .undecided, isPaired: false, keyRejected: false, busy: false, now: t0) == nil)
        p.finished(.paired, serial: "PHONE1", now: t0)
        // Done for this plug, even if the key is rejected later (no pairing loops).
        #expect(p.trigger(enabled: true, serial: "PHONE1", owner: .inUse, isPaired: true, keyRejected: true, busy: false, now: t0 + 600) == nil)
    }

    // MARK: Several phones

    /// A second phone on the cable is added; it never counts as the paired phone's lost key.
    @Test func aNewPhoneIsAddedAndNeverReplacesTheOneInUse() {
        var p = UsbAutoPairPolicy()
        #expect(p.trigger(enabled: true, serial: "NEW1", owner: .stranger, isPaired: true, keyRejected: true, busy: false, now: t0) == .newPhone)
        p.finished(.paired, serial: "NEW1", now: t0)
        #expect(p.trigger(enabled: true, serial: "NEW1", owner: .stored("new"), isPaired: true, keyRejected: true, busy: false, now: t0 + 1) == nil)
    }

    @Test func aStoredPhoneOnTheCableIsLeftAlone() {
        var p = UsbAutoPairPolicy()
        for rejected in [false, true] {
            #expect(p.trigger(enabled: true, serial: "POCO1", owner: .stored("poco"), isPaired: true, keyRejected: rejected, busy: false, now: t0) == nil)
        }
    }

    /// While nobody knows whose phone it is, nothing is paired.
    @Test func anUndecidedCableWaits() {
        var p = UsbAutoPairPolicy()
        #expect(p.trigger(enabled: true, serial: "X", owner: .undecided, isPaired: true, keyRejected: true, busy: false, now: t0) == nil)
        #expect(p.trigger(enabled: true, serial: "X", owner: .stranger, isPaired: true, keyRejected: false, busy: false, now: t0 + 1) == .newPhone)
    }

    @Test func onlyThePhoneInUseIsRepaired() {
        var p = UsbAutoPairPolicy()
        #expect(p.trigger(enabled: true, serial: "VIVO1", owner: .inUse, isPaired: true, keyRejected: false, busy: false, now: t0) == nil)
        #expect(p.trigger(enabled: true, serial: "VIVO1", owner: .inUse, isPaired: true, keyRejected: true, busy: false, now: t0) == .keyRejected)
    }

    /// After pairing, the tunnel's own watcher takes over and the serial briefly reads as
    /// unplugged: a rejected key right after that must not start a pairing loop.
    @Test func noRepairLoopAcrossTheWatcherHandOver() {
        var p = UsbAutoPairPolicy()
        #expect(p.trigger(enabled: true, serial: "PHONE1", owner: .undecided, isPaired: false, keyRejected: false, busy: false, now: t0) == .firstPairing)
        p.finished(.paired, serial: "PHONE1", now: t0)
        #expect(p.trigger(enabled: true, serial: nil, owner: .inUse, isPaired: true, keyRejected: false, busy: false, now: t0 + 1) == nil)
        #expect(p.trigger(enabled: true, serial: "PHONE1", owner: .inUse, isPaired: true, keyRejected: true, busy: false, now: t0 + 3) == nil)
        // Much later (a real re-pair elsewhere), a rejected key is repaired again.
        #expect(p.trigger(enabled: true, serial: nil, owner: .inUse, isPaired: true, keyRejected: true, busy: false, now: t0 + 700) == nil)
        #expect(p.trigger(enabled: true, serial: "PHONE1", owner: .inUse, isPaired: true, keyRejected: true, busy: false, now: t0 + 701) == .keyRejected)
    }

    /// The controller's real order: the pairing completes (isPaired, the watcher stops, serial
    /// nil) before `finished` runs. The guard must still arm.
    @Test func noRepairLoopInTheControllersCallOrder() {
        var p = UsbAutoPairPolicy()
        #expect(p.trigger(enabled: true, serial: "PHONE1", owner: .undecided, isPaired: false, keyRejected: false, busy: false, now: t0) == .firstPairing)
        #expect(p.trigger(enabled: true, serial: nil, owner: .inUse, isPaired: true, keyRejected: false, busy: true, now: t0 + 1) == nil)
        p.finished(.paired, serial: "PHONE1", now: t0 + 1)
        #expect(p.trigger(enabled: true, serial: nil, owner: .inUse, isPaired: true, keyRejected: false, busy: false, now: t0 + 2) == nil)
        #expect(p.trigger(enabled: true, serial: "PHONE1", owner: .inUse, isPaired: true, keyRejected: true, busy: false, now: t0 + 4) == nil)
    }

    /// Unpair is "Forget This Device": the phone still on the cable is not paired again (even
    /// across the watcher hand-over that reads as nil first), until it is unplugged and replugged.
    @Test func unpairHoldsUntilTheCableIsReplugged() {
        var p = UsbAutoPairPolicy()
        p.userUnpaired(serial: "PHONE1")
        // Hand-over: the pre-pairing watcher starts and reports nothing yet.
        #expect(p.trigger(enabled: true, serial: nil, owner: .undecided, isPaired: false, keyRejected: false, busy: false, now: t0) == nil)
        #expect(p.trigger(enabled: true, serial: "PHONE1", owner: .undecided, isPaired: false, keyRejected: false, busy: false, now: t0 + 2) == nil)
        #expect(p.trigger(enabled: true, serial: "PHONE1", owner: .undecided, isPaired: false, keyRejected: false, busy: false, now: t0 + 3600) == nil)
        // Another phone is not affected.
        #expect(p.trigger(enabled: true, serial: "PHONE2", owner: .undecided, isPaired: false, keyRejected: false, busy: false, now: t0 + 3601) == .firstPairing)
        p.finished(.failed, serial: "PHONE2", now: t0 + 3601)
        // PHONE1 unplugged, then plugged in again: pairs.
        #expect(p.trigger(enabled: true, serial: nil, owner: .undecided, isPaired: false, keyRejected: false, busy: false, now: t0 + 3700) == nil)
        #expect(p.trigger(enabled: true, serial: "PHONE1", owner: .undecided, isPaired: false, keyRejected: false, busy: false, now: t0 + 3710) == .firstPairing)
    }

    @Test func unpairWithNoPhoneAttachedDoesNotBlockTheNextPlug() {
        var p = UsbAutoPairPolicy()
        p.userUnpaired(serial: nil)
        #expect(p.trigger(enabled: true, serial: "PHONE1", owner: .undecided, isPaired: false, keyRejected: false, busy: false, now: t0) == .firstPairing)
    }

    @Test func aPairedMacOnlyRepairsWhenItsKeyIsRejected() {
        var p = UsbAutoPairPolicy()
        #expect(p.trigger(enabled: true, serial: "PHONE1", owner: .inUse, isPaired: true, keyRejected: false, busy: false, now: t0) == nil)
        #expect(p.trigger(enabled: true, serial: "PHONE1", owner: .inUse, isPaired: true, keyRejected: true, busy: false, now: t0) == .keyRejected)
    }

    @Test func respectsTheSwitchAndOtherPairings() {
        var p = UsbAutoPairPolicy()
        #expect(p.trigger(enabled: false, serial: "PHONE1", owner: .undecided, isPaired: false, keyRejected: false, busy: false, now: t0) == nil)
        #expect(p.trigger(enabled: true, serial: "PHONE1", owner: .undecided, isPaired: false, keyRejected: false, busy: true, now: t0) == nil)
        #expect(p.trigger(enabled: true, serial: "PHONE1", owner: .undecided, isPaired: false, keyRejected: false, busy: false, now: t0) == .firstPairing)
    }

    @Test func failuresBackOffThenStopUntilReplug() {
        var p = UsbAutoPairPolicy()
        var now = t0
        for (i, wait) in UsbAutoPairPolicy.failureBackoff.enumerated() {
            #expect(p.trigger(enabled: true, serial: "PHONE1", owner: .undecided, isPaired: false, keyRejected: false, busy: false, now: now) == .firstPairing)
            p.finished(.failed, serial: "PHONE1", now: now)
            if i < UsbAutoPairPolicy.failureBackoff.count - 1 {
                #expect(p.trigger(enabled: true, serial: "PHONE1", owner: .undecided, isPaired: false, keyRejected: false, busy: false, now: now + wait - 1) == nil)
            }
            now = now + wait
        }
        #expect(p.trigger(enabled: true, serial: "PHONE1", owner: .undecided, isPaired: false, keyRejected: false, busy: false, now: now + 3600) == nil)
        // Unplug and replug starts over.
        #expect(p.trigger(enabled: true, serial: nil, owner: .undecided, isPaired: false, keyRejected: false, busy: false, now: now) == nil)
        #expect(p.trigger(enabled: true, serial: "PHONE1", owner: .undecided, isPaired: false, keyRejected: false, busy: false, now: now) == .firstPairing)
    }

    @Test func thePhoneUsersNoIsRetriedOnlyAfterAMinute() {
        var p = UsbAutoPairPolicy()
        #expect(p.trigger(enabled: true, serial: "PHONE1", owner: .undecided, isPaired: false, keyRejected: false, busy: false, now: t0) != nil)
        p.finished(.refusedByPhone, serial: "PHONE1", now: t0)
        #expect(p.trigger(enabled: true, serial: "PHONE1", owner: .undecided, isPaired: false, keyRejected: false, busy: false, now: t0 + 59) == nil)
        #expect(p.trigger(enabled: true, serial: "PHONE1", owner: .undecided, isPaired: false, keyRejected: false, busy: false, now: t0 + 60) == .firstPairing)
    }

    @Test func anOldPhoneAppIsNotAskedAgainThisPlug() {
        var p = UsbAutoPairPolicy()
        _ = p.trigger(enabled: true, serial: "PHONE1", owner: .undecided, isPaired: false, keyRejected: false, busy: false, now: t0)
        p.finished(.unsupported, serial: "PHONE1", now: t0)
        #expect(p.trigger(enabled: true, serial: "PHONE1", owner: .undecided, isPaired: false, keyRejected: false, busy: false, now: t0 + 3600) == nil)
    }

    @Test func aDifferentPhoneStartsFresh() {
        var p = UsbAutoPairPolicy()
        _ = p.trigger(enabled: true, serial: "PHONE1", owner: .undecided, isPaired: false, keyRejected: false, busy: false, now: t0)
        p.finished(.unsupported, serial: "PHONE1", now: t0)
        #expect(p.trigger(enabled: true, serial: "PHONE2", owner: .undecided, isPaired: false, keyRejected: false, busy: false, now: t0) == .firstPairing)
    }

    /// "Pair now" in the guide: after Unpair, and after Conduit gave up.
    @Test func theUsersOwnClickEndsLeavingAlone() {
        func trigger(_ p: inout UsbAutoPairPolicy, at: TimeInterval) -> UsbAutoPairPolicy.Trigger? {
            p.trigger(enabled: true, serial: "PHONE1", owner: .undecided, isPaired: false, keyRejected: false, busy: false, now: t0 + at)
        }
        var p = UsbAutoPairPolicy()
        #expect(!p.isLeftAlone("PHONE1"))
        p.userUnpaired(serial: "PHONE1")
        #expect(trigger(&p, at: 0) == nil && p.isLeftAlone("PHONE1"))
        p.userAsked()
        #expect(trigger(&p, at: 1) == .firstPairing)
        for at in [1.0, 10, 40] {
            p.finished(.failed, serial: "PHONE1", now: t0 + at)
            if at < 40 { #expect(!p.isLeftAlone("PHONE1") && trigger(&p, at: at + 25) == .firstPairing) }
        }
        #expect(p.isLeftAlone("PHONE1") && trigger(&p, at: 1000) == nil, "gave up")
        p.userAsked()
        #expect(trigger(&p, at: 1001) == .firstPairing)
        p.finished(.paired, serial: "PHONE1", now: t0 + 1002)
        #expect(!p.isLeftAlone("PHONE1"), "paired is not left alone")
    }

    @Test func mapsFfiReasons() {
        #expect(UsbAutoPairPolicy.outcome(errorReason: "phone_off") == .refusedByPhone)
        #expect(UsbAutoPairPolicy.outcome(errorReason: "phone_paused") == .refusedByPhone)
        #expect(UsbAutoPairPolicy.outcome(errorReason: "unsupported") == .unsupported)
        #expect(UsbAutoPairPolicy.outcome(errorReason: "serial") == .failed)
        #expect(UsbAutoPairPolicy.outcome(errorReason: nil) == .failed)
    }

    @Test func loginItemIsRegisteredOnceThenLeftToTheUser() {
        #expect(LoginItemPolicy.shouldRegisterOnLaunch(alreadyDecided: false, isRegistered: false))
        #expect(!LoginItemPolicy.shouldRegisterOnLaunch(alreadyDecided: false, isRegistered: true))
        // The user removed it later: never added back behind their back.
        #expect(!LoginItemPolicy.shouldRegisterOnLaunch(alreadyDecided: true, isRegistered: false))
    }
}
