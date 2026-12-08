import Foundation
import Testing
@testable import ConduitHelpers

private final class Dummy {}

/// R-01: every attached store lets go of the client.
@MainActor
@Suite struct ClientAttachmentsTests {
    private final class Store {
        var client: Dummy?
    }

    @Test func detachAllReleasesTheClient() {
        let attachments = ClientAttachments<Dummy>()
        let stores = (0..<14).map { _ in Store() }
        for store in stores {
            attachments.register(attach: { store.client = $0 }, detach: { store.client = nil })
        }
        #expect(attachments.count == 14)
        weak var weakClient: Dummy?
        do {
            let client = Dummy()
            weakClient = client
            attachments.attachAll(client)
        }
        #expect(weakClient != nil)
        #expect(stores.allSatisfy { $0.client != nil })
        attachments.detachAll()
        #expect(weakClient == nil)
        #expect(stores.allSatisfy { $0.client == nil })
    }
}

/// F-05: the callback context is retained until released exactly once.
@Suite struct RetainedCallbackContextTests {
    @Test func keepsObjectAliveUntilReleased() {
        var ctx = RetainedCallbackContext<Dummy>()
        weak var weakObj: Dummy?
        var first: UnsafeMutableRawPointer?
        do {
            let obj = Dummy()
            weakObj = obj
            first = ctx.retain(obj)
            // A second retain reuses the first; one release still balances it.
            #expect(ctx.retain(obj) == first)
        }
        #expect(weakObj != nil)
        #expect(ctx.isHeld)
        #expect(ctx.pointer == first)
        ctx.release()
        #expect(weakObj == nil)
        #expect(!ctx.isHeld)
        #expect(ctx.pointer == nil)
        ctx.release() // idempotent
    }
}

/// F-24: stale start replies.
@Suite struct StreamStartGateTests {
    @Test func staleFailureCannotResetNewerStart() {
        var gate = StreamStartGate()
        let first = gate.begin()
        gate.end() // begin() of the second stream stops the first
        let second = gate.begin()
        let staleAccepted = gate.settle(first) // late failure of the first: ignored
        #expect(!staleAccepted)
        #expect(gate.isCurrent(second))
        let accepted = gate.settle(second)
        #expect(accepted)
        let again = gate.settle(second) // consumed
        #expect(!again)
    }

    @Test func replyAfterStopIsStale() {
        var gate = StreamStartGate()
        let token = gate.begin()
        gate.end()
        let accepted = gate.settle(token)
        #expect(!accepted)
        #expect(gate.pending == nil)
    }

    @Test func unwantedStreamPolicy() {
        // Idle Mac, phone streaming: stop it.
        #expect(UnwantedStreamPolicy.action(kind: 1, phaseIsStopped: false, controllerIdle: true, currentKind: nil) == .stop)
        // Never answer a stopped state with a stop (no loop).
        #expect(UnwantedStreamPolicy.action(kind: 1, phaseIsStopped: true, controllerIdle: true, currentKind: nil) == .ignore)
        // Camera -> mirror switch: the stale camera is stopped.
        #expect(UnwantedStreamPolicy.action(kind: 1, phaseIsStopped: false, controllerIdle: false, currentKind: 2) == .stop)
        // Same kind as the wanted stream: a stop by kind would kill the new one.
        #expect(UnwantedStreamPolicy.action(kind: 2, phaseIsStopped: false, controllerIdle: false, currentKind: 2) == .ignore)
    }
}

/// F-26: an orphaned toast is still dismissable and never clears the newer one.
@MainActor
@Suite struct ToastSlotTests {
    @Test func orphanReleaseLeavesCurrentAlone() {
        var slot = ToastSlot<Dummy>()
        let a = Dummy()
        let b = Dummy()
        let none = slot.install(a)
        #expect(none == nil)
        let replaced = slot.install(b)
        #expect(replaced === a)
        #expect(!slot.isCurrent(a))
        let orphanWasCurrent = slot.release(a)
        #expect(!orphanWasCurrent)
        #expect(slot.isCurrent(b))
        let currentReleased = slot.release(b)
        #expect(currentReleased)
        #expect(slot.current == nil)
        _ = slot.install(a)
        let taken = slot.take()
        #expect(taken === a)
        let empty = slot.take()
        #expect(empty == nil)
    }
}

/// F-25: a teardown claims `busy` only when free, so a reconnect can't start under it.
@Suite struct BusyClaimTests {
    enum Op: Equatable { case connecting, disarming }

    @Test func claimsOnlyWhenFree() {
        var busy: Op?
        let first = BusyClaim.claim(&busy, as: .disarming)
        #expect(first)
        #expect(busy == .disarming)
        let second = BusyClaim.claim(&busy, as: .connecting)
        #expect(!second)
        #expect(busy == .disarming)
        busy = .connecting
        let third = BusyClaim.claim(&busy, as: .disarming)
        #expect(!third)
        #expect(busy == .connecting)
    }
}

/// F-01: store only for the current, uncancelled attempt; confirm only when replacing.
@Suite struct QrPairingPolicyTests {
    @Test func storesOnlyCurrentUncancelledResult() {
        #expect(QrPairingPolicy.mayStore(resultGeneration: 3, currentGeneration: 3, cancelledByUser: false))
        #expect(!QrPairingPolicy.mayStore(resultGeneration: 3, currentGeneration: 3, cancelledByUser: true))
        #expect(!QrPairingPolicy.mayStore(resultGeneration: 2, currentGeneration: 3, cancelledByUser: false))
    }

    @Test func firstPairingAsksNothing() {
        #expect(!QrPairingPolicy.needsReplaceConfirmation(isPaired: false))
        #expect(QrPairingPolicy.needsReplaceConfirmation(isPaired: true))
    }
}

/// R-06: sleep ends PC Mode while the phone is reachable; wake probes the tunnel at once.
@Suite struct SleepWakePolicyTests {
    @Test func sleepStopsOnlyAnActivePcMode() {
        #expect(SleepWakePolicy.actions(for: .willSleep, pcModeActive: true) == [.stopPcMode])
        #expect(SleepWakePolicy.actions(for: .willSleep, pcModeActive: false).isEmpty)
    }

    @Test func wakeProbesTheTunnelAndLooksForThePhone() {
        let actions = SleepWakePolicy.actions(for: .didWake, pcModeActive: false)
        #expect(actions.first == .probeTunnel)
        #expect(actions.contains(.refreshDiscovery))
    }
}
