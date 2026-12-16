import Testing
@testable import ConduitHelpers

struct StreamStatsTests {
    @Test func steadyStreamHasNoLatenessAndNoStalls() {
        var s = StreamStats()
        // 60 fps for one second; the phone clock is 5 s behind the Mac's, delay constant.
        for i in 0..<60 {
            let t = 100.0 + Double(i) / 60
            s.record(arrival: t, ptsUs: UInt64((t - 5) * 1_000_000), bytes: 10_000)
        }
        let sum = s.takeSummary(now: 101.0)!
        #expect(sum.frames == 60)
        #expect(abs(sum.fps - 60) < 0.01)
        #expect(sum.lateP95Ms < 0.01)
        #expect(sum.stalls == 0)
        #expect(abs(sum.maxGapMs - 1000.0 / 60) < 0.01)
        #expect(abs(sum.kbps - 4_800) < 1)
    }

    @Test func lateFramesAndStallsShowUp() {
        var s = StreamStats()
        var pts: UInt64 = 0
        var t = 10.0
        for i in 0..<20 {
            pts += 16_667
            // Every fifth frame arrives 80 ms late; frame 10 follows a 300 ms stall.
            let late = i % 5 == 4 ? 0.080 : 0
            if i == 10 { t += 0.300 }
            t += 0.016667
            s.record(arrival: t + late, ptsUs: pts + (i >= 10 ? 300_000 : 0), bytes: 1_000)
        }
        let sum = s.takeSummary(now: t + 0.1)!
        #expect(sum.lateP50Ms < 1)
        #expect(sum.lateP95Ms > 70 && sum.lateP95Ms < 90)
        #expect(sum.stalls >= 1)
        #expect(sum.maxGapMs > 200)
    }

    @Test func windowsStartFreshButKeepTheBestDelay() {
        var s = StreamStats()
        s.record(arrival: 1.0, ptsUs: 1_000_000, bytes: 1)
        _ = s.takeSummary(now: 2.0)
        #expect(s.takeSummary(now: 3.0) == nil)
        // 50 ms worse than the best ever seen.
        s.record(arrival: 3.05, ptsUs: 3_000_000, bytes: 1)
        let sum = s.takeSummary(now: 4.0)!
        #expect(abs(sum.lateP50Ms - 50) < 0.5)
        s.reset()
        s.record(arrival: 5.05, ptsUs: 5_000_000, bytes: 1)
        #expect(s.takeSummary(now: 6.0)!.lateP50Ms < 0.01)
    }
}
