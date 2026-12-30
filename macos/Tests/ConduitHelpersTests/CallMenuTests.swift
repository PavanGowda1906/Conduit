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

    @Test func onlyACallThatRingsHere() {
        #expect(popup()?.title == "Incoming call" && popup()?.detail == "Ringing on Pixel 8" && popup()?.canControl == true)
        #expect(popup(control: false)?.detail == "Ringing on Pixel 8. Answer it on the phone.")
        #expect(popup(phone: nil)?.detail == "Ringing on your phone" && popup(phone: "")?.detail == "Ringing on your phone")
        #expect(popup(caller: "Ana")?.title == "Ana" && popup(caller: "Ana")?.detail == "Incoming call on Pixel 8")
        #expect(popup(control: false, caller: "Ana")?.detail == "Incoming call on Pixel 8. Answer it on the phone.")
        #expect(popup(.idle) == nil && popup(.talking) == nil)
        #expect(popup(incoming: false) == nil && popup(shared: false) == nil)
    }

    @Test func itComesOnceAndGoesWithTheRinging() {
        var k = CallPopupKeeper()
        #expect(k.update(nil, isLive: true) == .none)
        #expect(k.update(popup(), isLive: true) == popup().map(CallPopupKeeper.Step.show))
        #expect(k.update(popup(), isLive: true) == .none, "the same call again")
        #expect(k.update(popup(control: false), isLive: true) == popup(control: false).map(CallPopupKeeper.Step.show))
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
