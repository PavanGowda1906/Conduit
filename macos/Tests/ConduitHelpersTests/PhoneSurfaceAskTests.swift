import Foundation
import Testing
@testable import ConduitHelpers

struct PhoneSurfaceAskTests {
    private let now = Date(timeIntervalSince1970: 1_000)

    @Test func theSameRequestTwicePressesOnce() {
        let ask = PhoneSurfaceAsk<Int>()
        #expect(ask.presses(1, on: true, running: false, can: true, now: now))
        #expect(!ask.presses(1, on: true, running: false, can: true, now: now.addingTimeInterval(0.3)), "it is only just opening")
        #expect(!ask.presses(1, on: true, running: true, can: true, now: now.addingTimeInterval(5)), "open already")
        #expect(ask.presses(1, on: false, running: true, can: true, now: now.addingTimeInterval(6)))
        #expect(!ask.presses(1, on: false, running: false, can: true, now: now.addingTimeInterval(9)), "closed already")
    }

    @Test func whatCannotStartIsNotPressedButAlwaysStops() {
        let ask = PhoneSurfaceAsk<Int>()
        #expect(!ask.presses(2, on: true, running: false, can: false, now: now))
        #expect(ask.presses(2, on: false, running: true, can: false, now: now), "a refused start does not hold up the stop")
    }

    @Test func oneDoesNotHoldUpAnother() {
        let ask = PhoneSurfaceAsk<Int>()
        #expect(ask.presses(1, on: true, running: false, can: true, now: now))
        #expect(ask.presses(3, on: true, running: false, can: true, now: now))
        #expect(ask.presses(1, on: true, running: false, can: true, now: now.addingTimeInterval(-60)), "the clock was set back")
    }
}
