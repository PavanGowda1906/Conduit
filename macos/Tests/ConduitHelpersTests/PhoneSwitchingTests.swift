import Foundation
import Testing
@testable import ConduitHelpers

/// Ports of the Linux app's tests in `ui/phones.rs`, `state.rs` and `session.rs`.
@Suite struct PhoneSwitchingTests {
    private let t0 = Date(timeIntervalSince1970: 0)
    private let hour: TimeInterval = 3600
    private let trying = PhoneLink.trying(problem: nil, hadSession: false)

    private func two() -> [PhoneEntry] {
        [PhoneEntry(peerId: "a", name: "Mine", isInUse: true), PhoneEntry(peerId: "b", name: "Work", isNearby: true)]
    }

    @Test func phoneLinesSayWhatIsKnown() {
        var d = [PhoneEntry(peerId: "a", name: "V2437", isInUse: true), PhoneEntry(peerId: "b", name: "Pixel")]
        func line(_ i: Int, _ link: PhoneLink, at: TimeInterval = 0) -> String {
            PhoneSwitching.line(d[i], link: link, now: t0 + at)
        }
        #expect(line(0, .stopped) == "Not connected")
        #expect(line(0, trying) == "Looking for it…")
        d[0].isNearby = true
        #expect(line(0, trying) == "Connecting…")
        #expect(line(0, .active(badge: "USB · 3 ms")) == "Connected · USB · 3 ms")
        #expect(line(0, .active(badge: nil)) == "Connected")
        #expect(line(1, .active(badge: nil)) == "Not nearby")
        #expect(line(0, .trying(problem: nil, hadSession: true)) == "Reconnecting…")
        #expect(line(0, .trying(problem: "Paused on the phone", hadSession: true)) == "Paused on the phone")
        d[1].lastSeen = t0 + hour
        #expect(line(1, trying, at: 3 * hour) == "Last seen 2 h ago")
        #expect(line(1, trying, at: 30 * hour) == "Last seen yesterday")
        #expect(line(1, trying, at: 30) == "Last seen just now", "a clock that went back")
        #expect(line(1, trying, at: 24 * 12 * hour) == "Last seen 11 days ago")
        d[1].isNearby = true
        #expect(line(1, trying, at: 3 * hour) == "Nearby")
        d[1].isOnCable = true
        #expect(line(1, trying) == "On the USB cable")
    }

    @Test func aRefusedKeyAsksForPairingAgain() {
        let d = two()
        #expect(PhoneSwitching.line(d[0], link: trying, rejected: true, now: t0) == "Needs pairing again")
        #expect(PhoneSwitching.line(d[1], link: trying, rejected: true, now: t0) == "Nearby")
        #expect(PhoneSwitching.line(d[0], link: .active(badge: nil), rejected: true, now: t0) == "Connected")
    }

    @Test func theNthPhoneIsTheOneInTheList() {
        let d = two()
        #expect(PhoneSwitching.nth(1, of: d) == .alreadyInUse)
        #expect(PhoneSwitching.nth(2, of: d) == .phone("b"))
        #expect(PhoneSwitching.nth(3, of: d) == .none("There is no phone 3: 2 are paired"))
        #expect(PhoneSwitching.nth(2, of: [d[0]]) == .none("There is no phone 2: only one is paired"))
        #expect(PhoneSwitching.nth(0, of: d) != .alreadyInUse)
        #expect(PhoneSwitching.nth(1, of: []) == .none("No phone is paired yet"))
    }

    @Test func theMenuListsTheOtherPhones() {
        var work = two()[1]
        #expect(PhoneSwitching.menuTitle(work) == "Work · Nearby")
        work.isOnCable = true
        #expect(PhoneSwitching.menuTitle(work) == "Work · On the USB cable")
        (work.isOnCable, work.isNearby) = (false, false)
        #expect(PhoneSwitching.menuTitle(work) == "Work")
    }

    @Test func anotherPhoneIsOfferedOnlyWhenTheActiveOneIsAway() {
        var d = ["a", "b", "c"].map { PhoneEntry(peerId: $0, name: $0, isInUse: $0 == "a") }
        func offered(_ link: PhoneLink = .trying(problem: nil, hadSession: true), idle: Bool = true) -> String? {
            PhoneSwitching.offer(d, link: link, isIdle: idle)?.peerId
        }
        #expect(offered() == nil, "nobody is nearby")
        d[1].isNearby = true
        #expect(offered() == "b")
        d[2].isOnCable = true
        #expect(offered() == "c", "the cable first")
        #expect(offered(idle: false) == nil, "a pairing is open")
        d[0].isNearby = true
        #expect(offered() == nil, "it is about to reconnect")
        d[0].isNearby = false
        #expect(offered(.stopped) == nil, "the user disconnected")
        #expect(offered(.active(badge: nil)) == nil)
        d[0].isInUse = false
        #expect(offered() == nil, "no phone is in use")
    }

    @Test func onlyAPhoneTheConnectionModeCanReachIsOffered() {
        var d = ["a", "b"].map { PhoneEntry(peerId: $0, name: $0, isInUse: $0 == "a") }
        func offered(cable: Bool, wifi: Bool) -> String? {
            PhoneSwitching.offer(d, link: .trying(problem: nil, hadSession: true), isIdle: true, cable: cable, wifi: wifi)?.peerId
        }
        d[1].isNearby = true
        #expect(offered(cable: true, wifi: false) == nil, "USB only")
        #expect(offered(cable: false, wifi: true) == "b")
        (d[1].isNearby, d[1].isOnCable) = (false, true)
        #expect(offered(cable: false, wifi: true) == nil, "Wi-Fi only")
        #expect(offered(cable: true, wifi: false) == "b")
        // The one in use is on this Wi-Fi, but unplugged in USB Only.
        d[0].isNearby = true
        #expect(offered(cable: true, wifi: false) == "b")
        #expect(offered(cable: true, wifi: true) == nil)
    }

    // MARK: Names

    private func roster() -> PhoneRoster {
        var r = PhoneRoster()
        r.paired(peerId: "a", name: "V2437", usbSerial: nil, lanHost: nil, inUse: true)
        r.paired(peerId: "b", name: "V2437", usbSerial: "S1", lanHost: nil, inUse: false)
        return r
    }

    @Test func theListTellsTwoPhonesOfOneModelApart() {
        var r = roster()
        var l = PhoneSwitching.entries(r, inUse: "a", nearby: ["a"], cable: .other("S1"))
        #expect(l.map(\.name) == ["V2437", "V2437 (2)"])
        #expect(l.map(\.isNearby) == [true, false] && l.map(\.isOnCable) == [false, true])
        #expect(l.map(\.isInUse) == [true, false] && l.map(\.ownName) == [nil, nil])
        r.rename("b", to: " Work ")
        l = PhoneSwitching.entries(r, inUse: "a", nearby: [], cable: .absent)
        #expect(l[1].name == "Work" && l[1].ownName == "V2437" && !l[1].isOnCable)
        #expect(r.label("b") == "Work" && r.label(nil) == nil && r.label("x") == nil)
        #expect(PhoneSwitching.entries(r, inUse: "a", nearby: [], cable: .mine("S9"))[0].isOnCable)
    }

    @Test func anEmptyNameGoesBackToThePhonesOwn() {
        var r = roster()
        let step1 = r.rename("a", to: String(repeating: "x", count: 60))
        #expect(step1 && r.phone("a")?.displayName.count == PhoneRoster.maxNickname)
        let step2 = r.rename("a", to: "V2437")
        #expect(step2 && r.phone("a")?.nickname == nil)
        r.rename("a", to: "Mine")
        let step3 = r.rename("a", to: "  ")
        #expect(step3 && r.phone("a")?.displayName == "V2437")
        let step4 = r.rename("nobody", to: "x")
        #expect(!step4)
    }

    @Test func aNameSurvivesPairingAgain() {
        var r = roster()
        r.rename("a", to: "Mine")
        r.rename("b", to: "Work")
        r.paired(peerId: "a", name: "V2437", usbSerial: nil, lanHost: nil, inUse: true)
        #expect(r.phone("a")?.displayName == "Mine")
        // A new identity over the same cable, and one the user confirms.
        r.paired(peerId: "b2", name: "V2437", usbSerial: "S1", lanHost: nil, inUse: false)
        #expect(r.phone("b2")?.displayName == "Work")
        r.paired(peerId: "a2", name: "V2437", usbSerial: nil, lanHost: nil, inUse: false)
        r.merge(old: "a", into: "a2")
        #expect(r.label("a2") == "Mine")
    }

    @Test func aListFromAnOlderVersionStillLoads() throws {
        let old = #"{"phones":[{"peerId":"a","name":"V2437"}],"inUseId":"a"}"#
        let r = try JSONDecoder().decode(PhoneRoster.self, from: Data(old.utf8))
        #expect(r.inUse?.displayName == "V2437")
    }

    /// The entry "Pair Again" was pressed on is asked about first; still only a question.
    @Test func pairingAgainAsksAboutThatPhoneFirst() {
        var r = PhoneRoster()
        for id in ["a", "b", "c"] { r.paired(peerId: id, name: id == "b" ? "Pixel" : "V2437", usbSerial: nil, lanHost: nil, inUse: false) }
        r.paired(peerId: "new", name: " v2437", usbSerial: nil, lanHost: nil, inUse: false)
        #expect(r.likelySame(as: "new")?.peerId == "a")
        #expect(r.likelySame(as: "new", again: "c")?.peerId == "c")
        #expect(r.likelySame(as: "new", again: "b")?.peerId == "a", "another phone scanned it")
    }
}
