import ConduitHelpers
import Testing

struct TransferRateMeterTests {
    private func snap(_ id: UInt64, done: UInt64, total: UInt64 = 1_000_000) -> TransferSnapshot {
        TransferSnapshot(id: id, name: "f\(id).bin", toMac: true, totalBytes: total, doneBytes: done)
    }

    @Test func firstPollOnlySetsTheBaseline() {
        var m = TransferRateMeter()
        #expect(m.record([snap(1, done: 500)], at: 10) == 0)
        #expect(m.series.isEmpty)
        #expect(m.speed(of: 1) == nil)
    }

    @Test func aggregatesBytesPerSecondAcrossTransfers() {
        var m = TransferRateMeter()
        m.record([snap(1, done: 0), snap(2, done: 0)], at: 0)
        let rate = m.record([snap(1, done: 1000), snap(2, done: 500)], at: 0.5)
        #expect(rate == 3000)
        #expect(m.series == [3000])
        #expect(m.speed(of: 1) == 2000)
        #expect(m.currentSpeed == 3000)
    }

    @Test func newTransferCountsFromZeroAndFinishedOnesAreDropped() {
        var m = TransferRateMeter()
        m.record([snap(1, done: 0)], at: 0)
        m.record([snap(1, done: 100), snap(2, done: 300)], at: 1)
        #expect(m.series.last == 400)
        m.record([snap(2, done: 300)], at: 2)
        #expect(m.series.last == 0)
        #expect(m.speed(of: 1) == nil)
    }

    @Test func seriesIsBoundedAndTimeMustAdvance() {
        var m = TransferRateMeter(capacity: 3)
        for i in 0...6 { m.record([snap(1, done: UInt64(i) * 10)], at: Double(i)) }
        #expect(m.series.count == 3)
        #expect(m.record([snap(1, done: 999)], at: 6) == 10, "same timestamp is ignored")
        #expect(m.peak == 10)
    }

    @Test func remainingTimeUsesTheSmoothedSpeed() {
        var m = TransferRateMeter(alpha: 1)
        m.record([snap(1, done: 0, total: 10_000)], at: 0)
        m.record([snap(1, done: 2_000, total: 10_000)], at: 1)
        #expect(m.secondsRemaining(snap(1, done: 2_000, total: 10_000)) == 4)
        #expect(m.secondsRemaining(snap(9, done: 0)) == nil)
    }

    @Test func formatting() {
        #expect(TransferRateMeter.formatRemaining(0.2) == "1 s left")
        #expect(TransferRateMeter.formatRemaining(59) == "59 s left")
        #expect(TransferRateMeter.formatRemaining(61) == "2 min left")
        #expect(TransferRateMeter.formatRemaining(3_900) == "1 h 5 min left")
        #expect(TransferRateMeter.formatRate(2_097_152).hasSuffix("/s"))
        #expect(TransferSnapshot(id: 1, name: "e", toMac: false, totalBytes: 0, doneBytes: 0).fraction == 1)
    }
}
