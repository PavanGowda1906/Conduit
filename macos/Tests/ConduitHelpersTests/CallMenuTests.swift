import Foundation
import ConduitHelpers
import Testing

/// Port of the Linux app's `tray.rs` test.
@Suite struct CallMenuTests {
    @Test func callsShowTheirControls() {
        func rows(_ phase: CallMenu.Phase, incoming: Bool = true, control: Bool = true, shared: Bool = true) -> [String?] {
            let m = CallMenu(phase: phase, isIncoming: incoming, canControl: control, isShared: shared)
            return [m.title, m.answer, m.end]
        }
        #expect(rows(.ringing) == ["Incoming call", "Answer Call", "Decline Call"])
        #expect(rows(.ringing, incoming: false) == ["Calling…", nil, "End Call"])
        #expect(rows(.ringing, control: false) == ["Incoming call", nil, nil])
        #expect(rows(.talking) == ["On a call", nil, "End Call"])
        #expect(rows(.talking, control: false) == ["On a call", nil, nil], "no End without control")
        func title(_ phase: CallMenu.Phase, incoming: Bool = true) -> String? {
            CallMenu(phase: phase, isIncoming: incoming, canControl: true, isShared: true, caller: "Ana").title
        }
        #expect(title(.ringing) == "Incoming call · Ana" && title(.ringing, incoming: false) == "Calling · Ana")
        #expect(title(.talking) == "On a call · Ana" && title(.idle) == nil)
        #expect(rows(.idle) == [nil, nil, nil])
        #expect(rows(.ringing, shared: false) == [nil, nil, nil])
    }

    @Test func theMicrophoneGoesOffAndOn() {
        func mute(_ phase: CallMenu.Phase, _ buttons: CallButtons?) -> String? {
            CallMenu(phase: phase, isIncoming: true, canControl: true, isShared: true, buttons: buttons).mute
        }
        #expect(mute(.talking, CallButtons(canMute: true)) == "Mute Microphone")
        #expect(mute(.talking, CallButtons(canMute: true, isMuted: true)) == "Unmute Microphone")
        #expect(mute(.talking, nil) == nil && mute(.talking, CallButtons()) == nil, "an older phone app")
        #expect(mute(.ringing, CallButtons(canMute: true)) == nil && mute(.idle, CallButtons(canMute: true)) == nil)
    }

    /// Port of the Linux app's `call_alerts_on`.
    @Test func callsShowUntilTheUserTurnsThemOff() throws {
        let suite = "conduit.tests.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        #expect(CallMenu.isWanted(in: defaults))
        defaults.set(false, forKey: DefaultsKey.callAlerts.rawValue)
        #expect(!CallMenu.isWanted(in: defaults))
        defaults.set(true, forKey: DefaultsKey.callAlerts.rawValue)
        #expect(CallMenu.isWanted(in: defaults))
    }
}

@Suite struct CallPopupTests {
    private func popup(_ phase: CallMenu.Phase = .ringing, incoming: Bool = true, control: Bool = true, shared: Bool = true,
                       phone: String? = "Pixel 8", caller: String? = nil) -> CallPopup? {
        CallPopup(phase: phase, isIncoming: incoming, canControl: control, isShared: shared, phone: phone, caller: caller)
    }

    @Test func onlyACallThatRangHere() {
        #expect(popup()?.title == "Incoming call" && popup()?.detail == "Ringing on Pixel 8" && popup()?.canControl == true)
        #expect(popup(control: false)?.detail == "Ringing on Pixel 8. Answer it on the phone.")
        #expect(popup(phone: nil)?.detail == "Ringing on your phone" && popup(phone: "")?.detail == "Ringing on your phone")
        #expect(popup(caller: "Ana")?.title == "Ana" && popup(caller: "Ana")?.detail == "Incoming call on Pixel 8")
        #expect(popup(control: false, caller: "Ana")?.detail == "Incoming call on Pixel 8. Answer it on the phone.")
        #expect(popup(.idle) == nil && popup()?.isTalking == false)
        #expect(popup(incoming: false) == nil && popup(shared: false) == nil && popup(.talking, incoming: false) == nil)
    }

    @Test func itStaysAfterTheAnswer() {
        #expect(popup(.talking)?.isTalking == true && popup(.talking)?.title == "On a call" && popup(.talking)?.detail == "Pixel 8")
        #expect(popup(.talking, caller: "Ana")?.title == "Ana")
        #expect(popup(.talking, control: false)?.detail == "Pixel 8. End it on the phone.")
        var k = CallPopupKeeper()
        _ = k.update(popup(caller: "Ana"), isLive: true)
        #expect(k.update(popup(.talking, caller: "Ana"), isLive: true) == popup(.talking, caller: "Ana").map(CallPopupKeeper.Step.change))
        #expect(k.update(nil, isLive: true) == .hide, "it ended")
        _ = k.update(popup(), isLive: true)
        k.close()
        #expect(k.update(popup(.talking), isLive: true) == .none, "closed while it rang")
    }

    @Test func itComesOnceAndGoesWithTheRinging() {
        var k = CallPopupKeeper()
        #expect(k.update(nil, isLive: true) == .none)
        #expect(k.update(popup(), isLive: true) == popup().map(CallPopupKeeper.Step.show))
        #expect(k.update(popup(), isLive: true) == .none, "the same call again")
        #expect(k.update(popup(control: false), isLive: true) == popup(control: false).map(CallPopupKeeper.Step.change))
        #expect(k.update(nil, isLive: true) == .hide && k.update(nil, isLive: true) == .none)
        #expect(k.update(popup(), isLive: true) != .none, "the next call")
        #expect(k.update(nil, isLive: false) == .hide, "the phone is gone")
    }

    @Test func aNameThatComesLateChangesTheOneOnScreen() {
        var k = CallPopupKeeper()
        _ = k.update(popup(), isLive: true)
        #expect(k.update(popup(caller: "Ana"), isLive: true) == popup(caller: "Ana").map(CallPopupKeeper.Step.change))
        #expect(k.update(popup(caller: "Ana"), isLive: true) == .none)
        #expect(k.update(popup(), isLive: true) == popup().map(CallPopupKeeper.Step.change), "hidden again: Privacy Blur")
        k.close()
        #expect(k.update(popup(caller: "Ana"), isLive: true) == .none, "closed stays closed")
    }

    @Test func aClosedOneStaysClosedForThatCall() {
        var k = CallPopupKeeper()
        _ = k.update(popup(), isLive: true)
        k.close()
        #expect(k.update(popup(), isLive: true) == .none)
        #expect(k.update(nil, isLive: false) == .none && k.update(popup(), isLive: true) == .none, "the connection blinked")
        #expect(k.update(nil, isLive: true) == .none)
        #expect(k.update(popup(), isLive: true) != .none, "the next call")
    }
}

@Suite struct CallButtonsTests {
    @Test func theSpeakerIsAButtonOrAList() {
        func to(_ places: [CallButtons.Place], _ now: CallButtons.Place?) -> CallButtons.Place? { CallButtons(place: now, places: places).speakerSwitchesTo }
        #expect(to([.earpiece, .speaker], .earpiece) == .speaker && to([.earpiece, .speaker], .speaker) == .earpiece)
        #expect(to([.headset, .speaker], nil) == .speaker)
        #expect(to([.earpiece, .bluetooth, .speaker], .earpiece) == nil, "a list")
        #expect(CallButtons(place: .speaker, places: [.speaker]).places.isEmpty, "a tablet: nowhere else to go")
    }

    @Test func theClockIsThePhonesUnlessThatIsFarOff() {
        let now = Date(timeIntervalSince1970: 1_800_000_000), seen = now.addingTimeInterval(-3)
        func ms(_ ago: Double) -> Int64 { Int64((now.timeIntervalSince1970 - ago) * 1000) }
        #expect(CallClock.start(phoneMs: ms(90), seen: seen, now: now) == now.addingTimeInterval(-90))
        #expect(CallClock.start(phoneMs: ms(-5), seen: seen, now: now) == now, "its clock is a little ahead")
        #expect(CallClock.start(phoneMs: ms(-3 * 86_400), seen: seen, now: now) == seen && CallClock.start(phoneMs: 0, seen: seen, now: now) == seen)
        #expect(CallClock.text(since: now.addingTimeInterval(-7), now: now) == "0:07")
        #expect(CallClock.text(since: now.addingTimeInterval(-3_723), now: now) == "1:02:03")
        #expect(CallClock.text(since: now.addingTimeInterval(5), now: now) == "0:00")
        let both = CallButtons(isMuted: true, isOnHold: true)
        #expect(CallClock.line(since: now.addingTimeInterval(-102), now: now, buttons: both, phone: "Pixel 8") == "1:42 · On hold · Muted")
        #expect(CallClock.line(since: now, now: now, buttons: nil, phone: "Pixel 8") == "0:00 · Pixel 8")
    }

    @Test func whatIsHeardHereShowsWhateverHappens() throws {
        let made = { CallPopup(phase: .talking, isIncoming: false, canControl: true, isShared: true, phone: "Pixel 8", isOurs: $0) }
        #expect(made(false) == nil, "a call made on the phone has its place on Home")
        let popup = try #require(made(true))
        var keeper = CallPopupKeeper()
        #expect(keeper.update(popup, isLive: true) == .show(popup))
        keeper.close()
        #expect(keeper.update(popup, isLive: true) == .none, "closed by the user")
        #expect(keeper.update(popup, isLive: true, isHeardHere: true) == .show(popup), "a microphone or a recording runs")
        #expect(keeper.update(nil, isLive: false, isHeardHere: true) == .none, "the connection blinks: it stays")
        #expect(keeper.update(popup, isLive: true, isHeardHere: true) == .none)
        #expect(keeper.update(nil, isLive: true) == .hide)
        let now = Date()
        #expect(CallClock.line(since: now, now: now, buttons: nil, phone: "Pixel 8", isOnMac: true) == "0:00 · On this Mac")
        #expect(CallClock.line(since: now, now: now, buttons: nil, phone: "Pixel 8. End it on the phone.", isOnMac: true, ends: false)
            == "0:00 · On this Mac · Pixel 8. End it on the phone.")
    }

    @Test func aNameHasInitialsAndANumberHasNone() {
        #expect(CallPopup.initials(of: "Ana Torres") == "AT" && CallPopup.initials(of: "Ana Maria de la Torre") == "AT")
        #expect(CallPopup.initials(of: "mum") == "M" && CallPopup.initials(of: "Émile") == "É")
        #expect(CallPopup.initials(of: "+44 20 7946 0000") == nil && CallPopup.initials(of: "") == nil && CallPopup.initials(of: nil) == nil)
        #expect(CallPopup.initials(of: "Dr. Li (work)") == "DL")
    }

    @Test func onlyItsOwnClickAllowsIt() {
        #expect(CallHandover.setArguments(true, serial: "S1") == ["-s", "S1", "shell", "appops", "set", "com.conduit.companion", "MANAGE_ONGOING_CALLS", "allow"])
        #expect(CallHandover.setArguments(false, serial: "S1")?.last == "default")
        for serial in ["", "192.0.2.1:5555", "127.0.0.1:50123"] { #expect(CallHandover.setArguments(true, serial: serial) == nil, "\(serial)") }
        #expect(CallHandover.readArguments(serial: "127.0.0.1:50123", allowBridge: true) != nil)
        #expect(!PhoneSetup.Grant.allCases.contains { $0.rawValue == CallHandover.title }, "a yes to the phone's setup is no yes to this")
        #expect(CallHandover.question.contains("numbers") && CallHandover.question.contains("take it back"))
        #expect(CallHandover.isOn(succeeded: true, output: "MANAGE_ONGOING_CALLS: allow\n", error: "") == true)
        #expect(CallHandover.isOn(succeeded: true, output: "No operations.\nDefault mode: default\n", error: "") == false)
        #expect(CallHandover.isOn(succeeded: true, output: "MANAGE_ONGOING_CALLS: ignore", error: "") == false)
        #expect(CallHandover.isOn(succeeded: false, output: "", error: "Error: Unknown operation string: MANAGE_ONGOING_CALLS") == nil)
        #expect(CallHandover.isOn(succeeded: true, output: "Error: Unknown operation string: MANAGE_ONGOING_CALLS", error: "") == nil, "Android 10 says it so")
        #expect(CallHandover.isOn(succeeded: false, output: "", error: "error: closed") == nil)
    }
}
