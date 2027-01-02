@testable import ConduitHelpers
import Foundation
import Testing

@Suite struct BrokenScreenTests {
    private let start = Date(timeIntervalSinceReferenceDate: 0)
    private func at(_ s: TimeInterval) -> Date { start.addingTimeInterval(s) }

    private func ask(_ rule: inout MirrorForBrokenScreen, _ s: TimeInterval, phone: String? = "a", idle: Bool = true,
                     blur: Bool = false, reaches: Bool = true) -> Bool {
        rule.shouldOpen(phone: phone, isIdle: idle, isPrivate: blur, scrcpyReachesPhone: reaches, now: at(s))
    }

    @Test func mirrorComesWithThePhoneAndStaysClosedWhenTheUserClosesIt() {
        var r = MirrorForBrokenScreen()
        #expect(!ask(&r, 0, reaches: false), "waits for the phone, however long")
        #expect(ask(&r, 4000))
        #expect(!ask(&r, 4001), "asked after every change, opened once")
        #expect(!ask(&r, 9000), "closed by the user: it stays closed")
        // From the cable to Wi-Fi: the same visit.
        #expect(!ask(&r, 9001, reaches: false))
        #expect(!ask(&r, 9001 + MirrorForBrokenScreen.away - 1))
        // Unplugged and taken along, then back.
        #expect(!ask(&r, 9100, reaches: false))
        #expect(!ask(&r, 9110, reaches: false), "the first moment counts, not the last")
        #expect(ask(&r, 9100 + MirrorForBrokenScreen.away))
    }

    @Test func itIsOnlyForPhonesTheUserNamed() {
        var r = MirrorForBrokenScreen()
        #expect(!ask(&r, 0, phone: nil))
        #expect(ask(&r, 1, phone: "a"), "switched on while the phone is there: it comes right away")
        #expect(ask(&r, 2, phone: "b"), "another phone with a broken screen")
        #expect(!ask(&r, 3, phone: nil))
        #expect(ask(&r, 4, phone: "b"), "off and on again")
    }

    @Test func nothingPopsUpOverSomethingElseOrUnderPrivacyBlur() {
        var r = MirrorForBrokenScreen()
        #expect(!ask(&r, 0, idle: false), "PC Mode, the camera or a Mirror is open")
        #expect(!ask(&r, 5), "and closing that brings no Mirror")
        r = MirrorForBrokenScreen()
        #expect(!ask(&r, 0, blur: true))
        #expect(!ask(&r, 5), "switching the blur off is no wish for a picture either")
    }

    @Test func aDroppedConnectionBringsItBack() {
        var r = MirrorForBrokenScreen()
        #expect(r.dropped(now: at(0)) == nil, "no such phone here")
        #expect(ask(&r, 0))
        #expect(r.dropped(now: at(100)) == MirrorForBrokenScreen.pause)
        #expect(!ask(&r, 101), "the link needs a moment")
        #expect(ask(&r, 100 + MirrorForBrokenScreen.pause))
        // Gone meanwhile, back over Wi-Fi.
        #expect(r.dropped(now: at(200)) != nil)
        #expect(!ask(&r, 203, reaches: false))
        #expect(ask(&r, 210))
        // The user opened it first.
        #expect(r.dropped(now: at(300)) != nil)
        #expect(!ask(&r, 301, idle: false) && !ask(&r, 303, idle: false))
        #expect(!ask(&r, 310))
    }

    @Test func itGivesUpWhenItNeverWorks() {
        var r = MirrorForBrokenScreen()
        var t: TimeInterval = 0
        #expect(ask(&r, t))
        for _ in 1...MirrorForBrokenScreen.tries {
            t += 1
            #expect(r.dropped(now: at(t)) != nil)
            t += MirrorForBrokenScreen.pause
            #expect(ask(&r, t))
        }
        #expect(r.dropped(now: at(t + 1)) == nil)
        #expect(!ask(&r, t + 60))
        #expect(!ask(&r, t + 61, reaches: false))
        #expect(ask(&r, t + 61 + MirrorForBrokenScreen.away), "until the phone comes anew")
        // A picture that was there for a while starts the count again.
        #expect(r.dropped(now: at(t + 1000)) != nil)
    }

    @Test func theSwitchSaysWhatElseHelps() {
        #expect(BrokenScreen.whenOn(staysAllowed: false).contains(StaysAllowed.title))
        #expect(!BrokenScreen.whenOn(staysAllowed: true).contains(StaysAllowed.title))
        #expect(!BrokenScreen.whenOn(staysAllowed: nil).contains(StaysAllowed.title), "Android 10 and older forget no computer")
        #expect(!BrokenScreen.hiddenDetail.contains("look at the phone"))
        #expect(FirstSteps.brokenLater.contains("Set up your phone"))
    }

    @Test func aPhonePairedAgainKeepsItsSwitch() {
        let one = ChosenPhones(["a", "b"])
        #expect(one.moving("a", to: "c").peers == ["b", "c"])
        #expect(one.moving("x", to: "c") == one)
    }
}
