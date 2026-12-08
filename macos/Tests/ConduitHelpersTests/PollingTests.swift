import Testing
@testable import ConduitHelpers

/// R-40: poll backoff and ordered readers.
@Suite struct PollingTests {
    @Test func backoffDoublesAfterFailuresAndCaps() {
        let one: Duration = .seconds(1)
        #expect(PollBackoff.delay(after: 0, interval: one) == one)
        #expect(PollBackoff.delay(after: 1, interval: one) == .seconds(2))
        #expect(PollBackoff.delay(after: 2, interval: one) == .seconds(4))
        #expect(PollBackoff.delay(after: 3, interval: one) == .seconds(8))
        #expect(PollBackoff.delay(after: 50, interval: one) == PollBackoff.maxDelay)
        #expect(PollBackoff.delay(after: 1, interval: .seconds(3)) == .seconds(6))
        #expect(PollBackoff.delay(after: 2, interval: .seconds(3)) == PollBackoff.maxDelay)
    }

    @Test func anOlderReadNeverOverwritesANewerOne() {
        var reads = OrderedReads()
        let poll = reads.begin()
        let readBack = reads.begin()
        let newer = reads.accept(readBack)
        #expect(newer)
        let stale = reads.accept(poll)
        #expect(!stale, "the poll started first; its answer is older")
        let next = reads.begin()
        let fresh = reads.accept(next)
        #expect(fresh)
    }
}
