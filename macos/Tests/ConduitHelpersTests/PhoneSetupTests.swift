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

    /// Android 11 (Galaxy J6): one question it does not know made the whole phone "offline".
    @Test func anUnknownPermissionIsNothingToDo() {
        let refusal = "Error: Unknown operation string: TURN_SCREEN_ON\n"
        #expect(PhoneSetup.state(.screenWake, succeeded: false, output: "", error: refusal) == true)
        #expect(PhoneSetup.state(.screenWake, succeeded: false, output: refusal, error: "") == true)
        #expect(PhoneSetup.state(.screenWake, succeeded: false, output: "", error: "error: device offline") == nil)
        #expect(PhoneSetup.state(.screenCaptureNoPrompt, succeeded: true, output: "No operations.\nDefault mode: ignore", error: "") == false)
        #expect(PhoneSetup.state(.screenWake, succeeded: true, output: "TURN_SCREEN_ON: allow", error: "") == true)
    }

    /// MIUI keeps an app that may not start itself dead after an update or a restart of the phone,
    /// until someone opens it. Lines from a POCO M3 (MIUI 14).
    @Test func xiaomiPhonesMayStartConduitThemselves() {
        #expect(PhoneSetup.needed(sdk: 31, xiaomi: true).contains(.autostart))
        #expect(!PhoneSetup.needed(sdk: 31, xiaomi: false).contains(.autostart))
        #expect(PhoneSetup.Grant.automatic.contains(.autostart))
        #expect(PhoneSetup.isGranted(.autostart, checkOutput: "MIUIOP(10008): allow; time=+6h46m34s148ms ago\n"))
        #expect(!PhoneSetup.isGranted(.autostart, checkOutput: "MIUIOP(10008): ignore; rejectTime=+1m59s481ms ago\n"))
        #expect(!PhoneSetup.isGranted(.autostart, checkOutput: "No operations.\n"))
        #expect(PhoneSetup.checkArguments(.autostart, serial: "S1")
            == ["-s", "S1", "shell", "appops", "get", PhoneSetup.package, "10008"])
        #expect(PhoneSetup.grantArguments(.autostart, serial: "S1")
            == ["-s", "S1", "shell", "appops set com.conduit.companion 10008 allow; appops set com.conduit.companion 10008 allow"])
        // MIUI, HyperOS, neither, no answer.
        #expect(PhoneSetup.system("31\nV140\n\n").map { "\($0)" } == "\((sdk: 31, xiaomi: true))")
        #expect(PhoneSetup.system("35\n\nOS2.0\n").map { "\($0)" } == "\((sdk: 35, xiaomi: true))")
        #expect(PhoneSetup.system("36\n\n\n").map { "\($0)" } == "\((sdk: 36, xiaomi: false))")
        #expect(PhoneSetup.system("") == nil && PhoneSetup.system("x\nV140\n") == nil)
    }

    /// The phone app asks for these on every Android; an old one lists them and can never grant them.
    @Test func asksOnlyForWhatThisAndroidKnows() {
        let new: Set<PhoneSetup.Grant> = [.postNotifications, .nearbyDevices]
        let any = PhoneSetup.Grant.allCases.filter { $0 != .autostart && $0 != .storage }
        #expect(PhoneSetup.needed(sdk: 36) == any)
        #expect(PhoneSetup.needed(sdk: 30) == any.filter { !new.contains($0) })
        #expect(PhoneSetup.needed(sdk: 31).contains(.nearbyDevices) && !PhoneSetup.needed(sdk: 31).contains(.postNotifications))
        #expect(PhoneSetup.needed(sdk: 33).contains(.postNotifications))
        for sdk in [28, 29] {
            let old = PhoneSetup.needed(sdk: sdk)
            #expect(old.contains(.storage) && !old.contains(.allFilesAccess) && !old.contains(.wirelessDebuggingKeeper))
        }
        #expect(PhoneSetup.grantArguments(.storage, serial: "S1")?.last
            == "pm grant com.conduit.companion android.permission.READ_EXTERNAL_STORAGE;"
            + " pm grant com.conduit.companion android.permission.WRITE_EXTERNAL_STORAGE")
        #expect(PhoneSetup.isGranted(.storage, checkOutput: "android.permission.WRITE_EXTERNAL_STORAGE: granted=true"))
        #expect(!PhoneSetup.isGranted(.storage, checkOutput: "android.permission.READ_EXTERNAL_STORAGE: granted=true"))
        #expect(PhoneSetup.systemArguments(serial: "S1") == ["-s", "S1", "shell",
            "getprop ro.build.version.sdk; getprop ro.miui.ui.version.name; getprop ro.mi.os.version.name"])
        #expect(PhoneSetup.systemArguments(serial: "192.168.1.5:5555", allowBridge: true) == nil)
    }

    /// Every question gets an answer, or the phone is gone.
    @Test func oneSilentQuestionDoesNotHideTheOthers() {
        let asked: [PhoneSetup.Grant] = [.notificationAccess, .allFilesAccess, .screenWake]
        let answers: [PhoneSetup.Grant: Bool] = [.notificationAccess: true, .screenWake: true]
        #expect(PhoneSetup.result(asked: asked, answers: answers, stillThere: true)
                == [.notificationAccess: true, .allFilesAccess: false, .screenWake: true])
        #expect(PhoneSetup.result(asked: asked, answers: answers, stillThere: false).isEmpty)
    }

    @Test func aBrokenLinkIsNoRefusal() {
        for error in ["adb: device 'S1' not found\n", "error: device offline\n", "error: closed\n", "adb: no devices/emulators found\n"] {
            #expect(PhoneSetup.brokeOff(succeeded: false, error: error), "\(error)")
        }
        #expect(!PhoneSetup.brokeOff(succeeded: false, error: "\nException occurred while executing 'grant':\njava.lang.SecurityException"))
        #expect(!PhoneSetup.brokeOff(succeeded: false, error: "") && !PhoneSetup.brokeOff(succeeded: true, error: "error: closed"))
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
        #expect(!PhoneSetup.Grant.automatic.contains(.camera))
        #expect(PhoneSetup.grantArguments(.camera, serial: "S1") == ["-s", "S1", "shell", "pm", "grant", PhoneSetup.package, "android.permission.CAMERA"])
        #expect(PhoneSetup.isGranted(.camera, checkOutput: "android.permission.CAMERA: granted=true, flags=[ USER_SET ]"))
        #expect(!PhoneSetup.isGranted(.camera, checkOutput: "android.permission.CAMERA\nandroid.permission.CAMERA: granted=false"))
        #expect(!PhoneSetup.Grant.automatic.contains(.conduitInput))
        #expect(PhoneSetup.checkArguments(.screenWake, serial: "127.0.0.1:40000") == nil)
        #expect(PhoneSetup.checkArguments(.screenWake, serial: "127.0.0.1:40000", allowBridge: true)?.prefix(2) == ["-s", "127.0.0.1:40000"])
        #expect(PhoneSetup.grantArguments(.screenWake, serial: "192.168.1.5:5555", allowBridge: true) == nil)
    }
}
