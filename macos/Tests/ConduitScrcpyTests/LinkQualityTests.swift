import Foundation
import Testing
@testable import ConduitScrcpy

/// The same cases as in the Linux app (`embed/adapt.rs`).
struct LinkAdaptTests {
    private struct At: Equatable {
        let second: Int
        let step: LinkAdapt.Step
        init(_ second: Int, _ step: LinkAdapt.Step) { (self.second, self.step) = (second, step) }
    }

    private func run(_ a: inout LinkAdapt, _ seconds: Range<Int>, _ late: (Int) -> Int?) -> [At] {
        seconds.compactMap { s in a.tick(now: Double(s), lateMs: late(s), lighter: true).map { At(s, $0) } }
    }

    @Test func downAfterLastingDelayOnly() {
        var a = LinkAdapt()
        // Slow only while it starts, or now and then: nothing happens.
        #expect(run(&a, 0..<6) { _ in 900 }.isEmpty)
        #expect(run(&a, 6..<60) { $0 % 3 == 0 ? 400 : 20 }.isEmpty)
        #expect(run(&a, 60..<70) { _ in nil }.isEmpty)
        // Late for good: one step after three seconds, the next one not before it settled.
        #expect(run(&a, 70..<90) { _ in 400 } == [At(72, .down), At(80, .down), At(88, .down)])
        for s in 100..<130 { #expect(a.tick(now: Double(s), lateMs: 400, lighter: false) == nil, "nothing lighter left") }
    }

    @Test func upSlowlyAndSlowerWhenItDidNotLast() {
        var a = LinkAdapt()
        #expect(run(&a, 0..<400) { _ in 5 }.isEmpty, "never above the choice")
        #expect(run(&a, 400..<404) { _ in 300 } == [At(402, .down)])
        // Good, and the screen goes still at 500.
        #expect(run(&a, 404..<510) { $0 < 500 ? 5 : nil } == [At(500, .up)])
        #expect(run(&a, 510..<514) { _ in 300 } == [At(512, .down)])
        // It failed at once: twice the wait, even while nothing moves.
        #expect(run(&a, 514..<700) { _ in nil } == [At(638, .up)])
        // A screen that never rests waits three times as long.
        var b = LinkAdapt()
        #expect(run(&b, 0..<9) { _ in 300 } == [At(8, .down)])
        #expect(run(&b, 9..<300) { _ in 5 } == [At(194, .up)])
    }
}

struct LinkFollowerTests {
    /// Runs until the follower changes something, and does it.
    private func next(_ f: inout LinkFollower, _ now: inout Double, late: Int?, _ current: inout ScrcpyScreenOptions,
                      within: Int = 400) -> LinkFollower.Change? {
        for _ in 0..<within {
            now += 1
            if let change = f.tick(now: now, lateMs: late, current: current) {
                current = change.options
                f.opened(at: now)
                return change
            }
        }
        return nil
    }

    @Test func twoStepsDownAndBackToWhatWasChosen() throws {
        var chosen = ScrcpyScreenOptions(maxSize: nil, maxFPS: 120, bitRate: 12_000_000, codec: .h265)
        chosen.alwaysOnTop = true
        var (f, now, current) = (LinkFollower(), 0.0, chosen)
        let one = try #require(next(&f, &now, late: 400, &current))
        #expect(one.step == .down && one.options.maxSize == 1920 && one.options.maxFPS == 60 && one.options.bitRate == 7_200_000)
        #expect(one.options.alwaysOnTop && one.options.codec == .h265)
        let two = try #require(next(&f, &now, late: 400, &current))
        #expect(two.options.maxSize == 1280 && two.options.bitRate == 4_200_000)
        #expect(next(&f, &now, late: 400, &current) == nil, "that is the lightest")
        // The user changed something else meanwhile: it stays.
        current.alwaysOnTop = false
        #expect(try #require(next(&f, &now, late: nil, &current)).options == { var o = one.options; o.alwaysOnTop = false; return o }())
        #expect(try #require(next(&f, &now, late: nil, &current)).options == { var o = chosen; o.alwaysOnTop = false; return o }())
        #expect(next(&f, &now, late: nil, &current) == nil, "never above the choice")
    }

    /// The bridge caps every rate: from there down, or the first step would change nothing.
    @Test func stepsStartFromWhatTheBridgeCarries() throws {
        var (f, now, current) = (LinkFollower(), 0.0, ScrcpyScreenOptions(maxSize: 2400, maxFPS: 60, bitRate: 40_000_000))
        #expect(try #require(next(&f, &now, late: 400, &current)).options.bitRate == ScrcpyRouteTuning.mirrorBridgeMaxBitRate / 100 * 60)
    }

    @Test func aStepThatChangesNothingIsSkipped() {
        var (f, now, current) = (LinkFollower(), 0.0, ScrcpyScreenOptions(maxSize: 1024, maxFPS: 30, bitRate: 2_000_000))
        #expect(next(&f, &now, late: 400, &current) == nil)
    }

    @Test func aMirrorTheUserStartedAnewCountsFromItsOwnPicture() throws {
        var (f, now, current) = (LinkFollower(), 0.0, ScrcpyScreenOptions(maxSize: 1920, maxFPS: 60, bitRate: 10_000_000))
        _ = try #require(next(&f, &now, late: 400, &current))
        current = ScrcpyScreenOptions(maxSize: 1600, maxFPS: 60, bitRate: 6_000_000)
        #expect(next(&f, &now, late: nil, &current) == nil, "nothing to go back to")
        #expect(try #require(next(&f, &now, late: 400, &current)).options.maxSize == 1600)
    }

    /// Opening the window again takes a while: the time to settle begins when it is there.
    @Test func aWindowThatJustOpenedSettlesFirst() throws {
        var (f, now, current) = (LinkFollower(), 0.0, ScrcpyScreenOptions(maxSize: 1920, maxFPS: 60, bitRate: 10_000_000))
        _ = try #require(next(&f, &now, late: 400, &current))
        f.opened(at: now + 20)
        #expect(next(&f, &now, late: 400, &current, within: 25) == nil)
        #expect(next(&f, &now, late: 400, &current, within: 4) != nil)
    }

    /// Good minutes from before the user went to another app must not reopen the window as they come back.
    @Test func timeAwayDoesNotCount() throws {
        var (f, now, current) = (LinkFollower(), 0.0, ScrcpyScreenOptions(maxSize: 1920, maxFPS: 60, bitRate: 10_000_000))
        _ = try #require(next(&f, &now, late: 400, &current))
        #expect(next(&f, &now, late: nil, &current, within: 50) == nil)
        f.forget()
        now += 600
        #expect(next(&f, &now, late: nil, &current, within: 50) == nil)
        #expect(next(&f, &now, late: nil, &current, within: 20)?.step == .up)
    }
}
