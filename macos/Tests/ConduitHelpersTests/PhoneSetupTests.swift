import Foundation
import Testing
@testable import ConduitHelpers

@Suite struct PhoneSetupTests {
    @Test func everyCommandTargetsTheSerialWithFixedArguments() {
        for grant in PhoneSetup.Grant.allCases {
            for args in [PhoneSetup.checkArguments(grant, serial: "TESTSERIAL01"), PhoneSetup.grantArguments(grant, serial: "TESTSERIAL01")] {
                #expect(args?.prefix(3) == ["-s", "TESTSERIAL01", "shell"])
            }
        }
        #expect(PhoneSetup.grantArguments(.notificationAccess, serial: "S1")?.last == PhoneSetup.listenerComponent)
    }

    /// Rule 2/3: never a TCP, Shizuku, bridge or mDNS serial, never a shell-unsafe string.
    @Test func refusesNonUsbSerials() {
        for bad in ["", "192.168.1.5:5555", "127.0.0.1:40000", "adb-x._adb-tls-connect._tcp", "a b", "x;reboot", String(repeating: "a", count: 65)] {
            #expect(PhoneSetup.checkArguments(.allFilesAccess, serial: bad) == nil, "\(bad)")
            #expect(PhoneSetup.grantArguments(.allFilesAccess, serial: bad) == nil, "\(bad)")
        }
    }

    @Test func readsNotificationListenerState() {
        #expect(PhoneSetup.isGranted(.notificationAccess, checkOutput: "com.other/.L:com.conduit.companion/com.conduit.companion.NotificationRelayService\n"))
        #expect(PhoneSetup.isGranted(.notificationAccess, checkOutput: "com.conduit.companion/.NotificationRelayService"))
        #expect(!PhoneSetup.isGranted(.notificationAccess, checkOutput: "null\n"))
        #expect(!PhoneSetup.isGranted(.notificationAccess, checkOutput: "com.other/.L\n"))
    }

    @Test func readsAllFilesAccessState() {
        #expect(PhoneSetup.isGranted(.allFilesAccess, checkOutput: "Uid mode: MANAGE_EXTERNAL_STORAGE: allow\nMANAGE_EXTERNAL_STORAGE: default; time=+2m ago\n"))
        #expect(!PhoneSetup.isGranted(.allFilesAccess, checkOutput: "Uid mode: MANAGE_EXTERNAL_STORAGE: default\n"))
        #expect(!PhoneSetup.isGranted(.allFilesAccess, checkOutput: "No operations.\n"))
    }

    @Test func readsPostNotificationsState() {
        #expect(PhoneSetup.isGranted(.postNotifications, checkOutput: "  android.permission.POST_NOTIFICATIONS: granted=true, flags=[ USER_SET ]"))
        #expect(!PhoneSetup.isGranted(.postNotifications, checkOutput: "  android.permission.POST_NOTIFICATIONS: granted=false, flags=[ USER_SET ]"))
    }
}
