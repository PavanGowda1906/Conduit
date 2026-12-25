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
