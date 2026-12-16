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

    @Test func readsTheNewGrants() {
        #expect(PhoneSetup.isGranted(.batteryUnrestricted, checkOutput: "system,com.android.x,1000\nuser,com.conduit.companion,10259\n"))
        #expect(!PhoneSetup.isGranted(.batteryUnrestricted, checkOutput: "user,com.conduit.companion.other,10259\n"))
        #expect(PhoneSetup.isGranted(.screenWake, checkOutput: "TURN_SCREEN_ON: allow; time=+1s ago"))
        #expect(PhoneSetup.isGranted(.screenWake, checkOutput: "Error: Unknown operation string: TURN_SCREEN_ON"))
        #expect(!PhoneSetup.isGranted(.screenWake, checkOutput: "TURN_SCREEN_ON: default; rejectTime=+1m ago"))
        #expect(PhoneSetup.isGranted(.screenCaptureNoPrompt, checkOutput: "PROJECT_MEDIA: allow"))
        #expect(!PhoneSetup.isGranted(.screenCaptureNoPrompt, checkOutput: "PROJECT_MEDIA: ignore; rejectTime=+35m ago"))
        let granted = "android.permission.BLUETOOTH_ADVERTISE: granted=true\nandroid.permission.BLUETOOTH_CONNECT: granted=true"
        #expect(PhoneSetup.isGranted(.nearbyDevices, checkOutput: granted))
        #expect(!PhoneSetup.isGranted(.nearbyDevices, checkOutput: "android.permission.BLUETOOTH_ADVERTISE: granted=false"))
        #expect(PhoneSetup.isGranted(.nearbyDevices, checkOutput: "no bluetooth permissions on this API level"))
        #expect(PhoneSetup.isGranted(.wirelessDebuggingKeeper, checkOutput: "android.permission.WRITE_SECURE_SETTINGS: granted=true"))
        #expect(PhoneSetup.isGranted(.conduitInput, checkOutput: "com.x/.A:\(PhoneSetup.inputService)\n"))
        #expect(!PhoneSetup.isGranted(.conduitInput, checkOutput: "null\n"))
    }

    @Test func conduitInputKeepsOtherServicesAndRefusesOddLists() {
        let args = PhoneSetup.grantArguments(.conduitInput, serial: "S1", current: "com.x/com.x.Svc\n")
        #expect(args?.last?.contains("'com.x/com.x.Svc:\(PhoneSetup.inputService)'") == true)
        #expect(PhoneSetup.grantArguments(.conduitInput, serial: "S1", current: "null")?.last?.contains("'\(PhoneSetup.inputService)'") == true)
        for bad in ["com.x/.A'; reboot", "a b", "$(id)", "x`y`"] {
            #expect(PhoneSetup.grantArguments(.conduitInput, serial: "S1", current: bad) == nil, "\(bad)")
        }
    }

    /// Automatic setup never grants silent capture or remote input; the bridge only on request.
    @Test func consentAndBridgeRules() {
        #expect(!PhoneSetup.Grant.automatic.contains(.screenCaptureNoPrompt))
        #expect(!PhoneSetup.Grant.automatic.contains(.conduitInput))
        #expect(PhoneSetup.checkArguments(.screenWake, serial: "127.0.0.1:40000") == nil)
        #expect(PhoneSetup.checkArguments(.screenWake, serial: "127.0.0.1:40000", allowBridge: true)?.prefix(2) == ["-s", "127.0.0.1:40000"])
        #expect(PhoneSetup.grantArguments(.screenWake, serial: "192.168.1.5:5555", allowBridge: true) == nil)
    }
}
