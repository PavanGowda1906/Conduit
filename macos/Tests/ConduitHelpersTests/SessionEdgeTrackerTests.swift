import Testing
@testable import ConduitHelpers

@Suite struct SessionEdgeTrackerTests {
    @Test func startPeerAndEnd() {
        var t = SessionEdgeTracker()
        #expect(t.observe(active: false, epoch: 0, peerKnown: false).isEmpty)
        #expect(t.observe(active: true, epoch: 1, peerKnown: false) == [.started(epoch: 1)])
        // The late `sys.hello` arrives as a later snapshot of the same session.
        #expect(t.observe(active: true, epoch: 1, peerKnown: true) == [.peerIdentified])
        // Problem-only or duplicate snapshots: nothing.
        #expect(t.observe(active: true, epoch: 1, peerKnown: true).isEmpty)
        #expect(t.observe(active: false, epoch: 1, peerKnown: false) == [.ended])
        #expect(t.observe(active: false, epoch: 1, peerKnown: false).isEmpty)
        #expect(!t.isActive)
    }

    @Test func startWithPeerInSameSnapshot() {
        var t = SessionEdgeTracker()
        #expect(t.observe(active: true, epoch: 4, peerKnown: true) == [.started(epoch: 4), .peerIdentified])
    }

    /// Auto mode moves Wi-Fi onto USB: a new epoch without leaving Active is a replacement, and
    /// the phone (kept in the snapshot) is not identified again.
    @Test func newEpochWhileActiveIsReplaced() {
        var t = SessionEdgeTracker()
        _ = t.observe(active: true, epoch: 1, peerKnown: true)
        #expect(t.observe(active: true, epoch: 2, peerKnown: true) == [.replaced(epoch: 2)])
        #expect(t.activeEpoch == 2)
    }

    /// The snapshot in between was coalesced away: `Active(1)` -> `Active(3)` still reads as one
    /// replacement, not a missed end and start.
    @Test func coalescedReconnectIsReplaced() {
        var t = SessionEdgeTracker()
        _ = t.observe(active: true, epoch: 1, peerKnown: false)
        #expect(t.observe(active: true, epoch: 3, peerKnown: false) == [.replaced(epoch: 3)])
    }

    /// A reconnect clears the peer: the new session identifies the phone again.
    @Test func reconnectStartsAndIdentifiesAgain() {
        var t = SessionEdgeTracker()
        _ = t.observe(active: true, epoch: 1, peerKnown: true)
        #expect(t.observe(active: false, epoch: 1, peerKnown: false) == [.ended])
        #expect(t.observe(active: true, epoch: 2, peerKnown: false) == [.started(epoch: 2)])
        #expect(t.observe(active: true, epoch: 2, peerKnown: true) == [.peerIdentified])
    }

    /// A new client counts from 0 again, so its first session can reuse the old epoch number:
    /// still a start, because the tracker went inactive in between (client reset).
    @Test func sameEpochAfterClientResetIsAStart() {
        var t = SessionEdgeTracker()
        _ = t.observe(active: true, epoch: 1, peerKnown: true)
        #expect(t.observe(active: false, epoch: 1, peerKnown: false) == [.ended])
        #expect(t.observe(active: true, epoch: 1, peerKnown: true) == [.started(epoch: 1), .peerIdentified])
    }
}
