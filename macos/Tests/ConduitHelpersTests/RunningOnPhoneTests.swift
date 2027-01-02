import Foundation
import Testing
@testable import ConduitHelpers

@Suite struct RunningOnPhoneTests {
    private let now = Date(timeIntervalSince1970: 1_700_000_000)

    private func thing(_ key: String = "k", title: String = "big.zip", text: String = "", kind: RunningOnPhone.Kind = .progress, permille: Int? = nil,
                       underWay: Bool = false, clock: Double? = nil, down: Bool = false, short: String = "", buttons: [RunningOnPhone.Button] = []) -> RunningOnPhone {
        RunningOnPhone(key: key, package: "com.example.dl", app: "Files", title: title, text: text, kind: kind, permille: permille, isUnderWay: underWay,
                       clockAt: clock.map { now.addingTimeInterval($0) }, countsDown: down, short: short, buttons: buttons)
    }

    @Test func aDownloadSaysHowFarItIsOnce() {
        let a = thing(text: "34 %", permille: 340)
        #expect(a.name == "big.zip" && a.detail == "Files" && a.value(at: now) == "34%")
        #expect(thing(text: "12 MB of 40 MB\nWi-Fi", permille: 304).detail == "Files · 12 MB of 40 MB Wi-Fi")
        #expect(thing(permille: 999).percent == 99, "not done before it is")
        #expect([-5, 4000].map { thing(permille: $0).percent } == [0, 100])
        #expect(thing(underWay: true).value(at: now) == "In progress" && thing(underWay: true).spoken(at: now) == "big.zip, Files, In progress")
        #expect(thing(permille: 340) == thing(permille: 349), "a step nobody sees changes nothing")
    }

    @Test func aTimerCountsDownAndStopsAtItsEnd() {
        let timer = thing(title: "Tea", kind: .timer, clock: 65, down: true)
        #expect(timer.value(at: now) == "1:05" && timer.value(at: now.addingTimeInterval(64.9)) == "0:00")
        #expect(timer.value(at: now.addingTimeInterval(500)) == "0:00")
        #expect(timer.nextChange(after: now) == now.addingTimeInterval(1))
        #expect(timer.nextChange(after: now.addingTimeInterval(65)) == nil)
        let half = timer.nextChange(after: now.addingTimeInterval(0.4))!
        #expect(abs(half.timeIntervalSince(now) - 1) < 0.001)
    }

    @Test func aStopwatchCountsUp() {
        let watch = thing(title: "Run", kind: .stopwatch, clock: -3_725)
        #expect(watch.value(at: now) == "1:02:05")
        #expect(watch.nextChange(after: now)! > now)
        #expect(thing(permille: 5).nextChange(after: now) == nil, "nothing ticks without a clock")
        #expect(watch == thing(title: "Run", kind: .stopwatch, clock: -3_725.2), "told again some milliseconds later")
    }

    @Test func aHiddenOneShowsItsAppOnly() {
        let hidden = thing(title: "", permille: 500)
        #expect(hidden.name == "Files" && hidden.detail.isEmpty && hidden.menuTitle(at: now) == "Files · 50%")
    }

    @Test func theAppsOwnWordsComeBeforeThePercentage() {
        let way = thing(title: "Turn left", text: "300 m", kind: .navigation, permille: 400, short: "300 m")
        #expect(way.value(at: now) == "300 m" && way.detail == "Files")
        #expect(thing(title: String(repeating: "x", count: 60)).menuTitle(at: now).count == 22)
    }

    @Test func theOrderStaysWhateverReportsLast() {
        let list = [thing("b"), thing("a"), thing("z", kind: .timer), thing("c", kind: .navigation)]
        #expect(RunningOnPhone.sorted(list).map(\.key) == ["c", "z", "a", "b"])
        #expect(RunningOnPhone.sorted(list.reversed()) == RunningOnPhone.sorted(list))
    }

    @Test func theRestIsOneClickAway() {
        func shown(_ n: Int, _ isOpen: Bool) -> String { let s = RunningOnPhone.shown(of: n, isOpen: isOpen); return "\(s.count) \(s.button ?? "-")" }
        #expect([shown(0, false), shown(3, false), shown(3, true)] == ["0 -", "3 -", "3 -"])
        #expect([shown(5, false), shown(5, true)] == ["3 2 more", "5 Less"])
    }

    @Test func atMostTwoButtonsThatSaySomething() {
        let b = ["Pause", " ", "Cancel", "Share"].enumerated().map { RunningOnPhone.Button(index: UInt8($0), title: $1) }
        #expect(thing(buttons: b).buttons.map(\.index) == [0, 2])
    }

    @Test func everyKindHasASymbolOfItsOwn() {
        #expect(Set(RunningOnPhone.Kind.allCases.map { thing(kind: $0).symbol }).count == RunningOnPhone.Kind.allCases.count)
    }

    @Test func thePaceLetsTheFirstThroughAndTellsHowLongToWait() {
        var pace = Pace(seconds: 1)
        #expect(pace.wait(at: now) == nil)
        #expect(abs(pace.wait(at: now.addingTimeInterval(0.25))! - 0.75) < 0.001)
        #expect(pace.wait(at: now.addingTimeInterval(1.01)) == nil)
        #expect(pace.wait(at: now.addingTimeInterval(-500)) == nil, "the clock was set back")
    }
}
