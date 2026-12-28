import Testing
@testable import ConduitHelpers

/// `stays_allowed.rs` has the same tests.
@Suite struct StaysAllowedTests {
    @Test func whatThePhoneSays() {
        #expect(StaysAllowed.isOn("36\nnull\n") == false, "never touched: seven days")
        #expect(StaysAllowed.isOn("30\r\n604800000\r\n") == false)
        #expect(StaysAllowed.isOn("36\n0\n") == true)
        // 9 and 10 take the setting and do nothing with it.
        #expect(StaysAllowed.isOn("29\n0\n") == nil && StaysAllowed.isOn("28\nnull\n") == nil)
        #expect(StaysAllowed.isOn("") == nil && StaysAllowed.isOn("36\n") == nil)
        #expect(StaysAllowed.isOn("36\ncmd: Can't find service: settings\n") == nil)
    }

    @Test func theCommands() {
        #expect(StaysAllowed.setArguments(true, serial: "S1")
            == ["-s", "S1", "shell", "settings", "put", "global", "adb_allowed_connection_time", "0"])
        #expect(StaysAllowed.setArguments(false, serial: "S1")?.last == "604800000")
        #expect(StaysAllowed.readArguments(serial: "S1")?.prefix(3) == ["-s", "S1", "shell"])
        for serial in ["", "192.168.1.5:5555", "adb-S1-x._adb-tls-connect._tcp"] {
            #expect(StaysAllowed.setArguments(true, serial: serial, allowBridge: true) == nil, "\(serial)")
            #expect(StaysAllowed.readArguments(serial: serial, allowBridge: true) == nil, "\(serial)")
        }
        #expect(StaysAllowed.setArguments(true, serial: "127.0.0.1:50123") == nil)
        #expect(StaysAllowed.setArguments(true, serial: "127.0.0.1:50123", allowBridge: true) != nil)
    }

    /// Nothing else that is allowed on the phone brings it along.
    @Test func noGrantTouchesIt() {
        for grant in PhoneSetup.Grant.allCases {
            let args = PhoneSetup.grantArguments(grant, serial: "S1") ?? []
            #expect(!args.joined(separator: " ").contains("adb_allowed_connection_time"), "\(grant)")
        }
    }
}
