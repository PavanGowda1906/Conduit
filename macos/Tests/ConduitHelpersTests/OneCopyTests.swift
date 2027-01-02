import Foundation
import Testing
@testable import ConduitHelpers

@Suite struct OneCopyTests {
    private func copy(_ pid: Int32, _ second: Double) -> OneCopy.Copy { .init(pid: pid, startedAt: Date(timeIntervalSince1970: second)) }

    @Test func theLaterCopyMakesWay() {
        let first = copy(900, 10), second = copy(100, 20)
        #expect(OneCopy.elder(than: second, among: [first, second]) == first, "numbers start over, time doesn't")
        #expect(OneCopy.elder(than: first, among: [first, second]) == nil)
        #expect(OneCopy.elder(than: copy(7, 30), among: [second, first]) == first)
    }

    @Test func aloneItStarts() {
        #expect(OneCopy.elder(than: copy(1, 1), among: []) == nil)
        #expect(OneCopy.elder(than: copy(1, 1), among: [copy(1, 1)]) == nil)
    }

    @Test func ofTwoStartedAtOnceOneStays() {
        let a = copy(5, 1), b = copy(6, 1)
        #expect(OneCopy.elder(than: a, among: [a, b]) == nil && OneCopy.elder(than: b, among: [a, b]) == a)
    }

    @Test func aProcessSaysWhenItStarted() throws {
        let me = try #require(OneCopy.started(ProcessInfo.processInfo.processIdentifier))
        #expect(me <= Date() && me > Date(timeIntervalSinceNow: -86_400))
        #expect(OneCopy.started(-5) == nil)
    }
}
