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
                       phone: String? = "Pixel 8") -> CallPopup? {
        CallPopup(phase: phase, isIncoming: incoming, canControl: control, isShared: shared, phone: phone)
    }

    @Test func onlyACallThatRingsHere() {
        #expect(popup()?.title == "Incoming call" && popup()?.detail == "Ringing on Pixel 8" && popup()?.canControl == true)
        #expect(popup(control: false)?.detail == "Ringing on Pixel 8. Answer it on the phone.")
        #expect(popup(phone: nil)?.detail == "Ringing on your phone" && popup(phone: "")?.detail == "Ringing on your phone")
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

    @Test func aClosedOneStaysClosedForThatCall() {
        var k = CallPopupKeeper()
        _ = k.update(popup(), isLive: true)
        k.close()
        #expect(k.update(popup(), isLive: true) == .none)
        #expect(k.update(nil, isLive: false) == .none && k.update(popup(), isLive: true) == .none, "the connection blinked")
        #expect(k.update(nil, isLive: true) == .none)
        #expect(k.update(popup(), isLive: true) != .none, "the next call")
    }

    @Test func thePhonesOwnCallAppsAreKnown() {
        for name in ["com.android.dialer", "com.google.android.dialer", "com.samsung.android.dialer", "com.samsung.android.incallui",
                     "com.android.server.telecom", "com.android.phone"] {
            #expect(CallPopup.isCallApp(name), "\(name)")
        }
        #expect(!CallPopup.isCallApp("com.whatsapp") && !CallPopup.isCallApp("com.example.phonebook"))
    }
}
