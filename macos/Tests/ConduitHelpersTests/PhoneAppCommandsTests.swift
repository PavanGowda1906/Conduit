import Testing
@testable import ConduitHelpers

@Suite struct PhoneAppCommandsTests {
    @Test func appInfoOpensDetailsSettingsForAValidPackage() throws {
        #expect(try PhoneAppCommands.appInfo(package: "com.whatsapp") ==
            ["shell", "am", "start", "-a", "android.settings.APPLICATION_DETAILS_SETTINGS", "-d", "package:com.whatsapp"])
    }

    /// `adb shell` joins arguments into a device shell string: nothing but the package grammar passes.
    @Test func rejectsShellMetacharactersInPackages() {
        for bad in ["com.x;reboot", "com.x y", "com.x$(id)", "com.x`id`", "com.x|sh", "nodot", "", "com..x", "1com.x"] {
            #expect(throws: PhoneAppCommands.Failure.invalidPackage) { try PhoneAppCommands.appInfo(package: bad) }
            #expect(throws: PhoneAppCommands.Failure.invalidPackage) { try PhoneAppCommands.uninstall(package: bad) }
        }
    }

    @Test func uninstallNeverTargetsTheCompanionOrSystemApps() throws {
        #expect(try PhoneAppCommands.uninstall(package: "org.fdroid.fdroid") == ["uninstall", "org.fdroid.fdroid"])
        #expect(throws: PhoneAppCommands.Failure.protectedPackage) {
            try PhoneAppCommands.uninstall(package: PhoneAppCommands.companionPackage)
        }
        #expect(PhoneAppCommands.canUninstall(package: "org.fdroid.fdroid", isSystem: false))
        #expect(!PhoneAppCommands.canUninstall(package: "com.android.settings", isSystem: true))
        #expect(!PhoneAppCommands.canUninstall(package: PhoneAppCommands.companionPackage, isSystem: false))
        #expect(!PhoneAppCommands.canUninstall(package: "bad pkg", isSystem: false))
    }

    @Test func installStreamsAnAbsoluteApkPath() throws {
        let path = "/Users/me/Downloads/My App (1).apk"
        #expect(try PhoneAppCommands.install(apkPath: path) == ["install", "--streaming", "-r", path])
        #expect(try PhoneAppCommands.install(apkPath: "/tmp/A.APK") == ["install", "--streaming", "-r", "/tmp/A.APK"])
        for bad in ["relative.apk", "/tmp/notes.txt", "/tmp/x.apks", "/tmp/a\n.apk", "-r.apk", ""] {
            #expect(throws: PhoneAppCommands.Failure.invalidApk) { try PhoneAppCommands.install(apkPath: bad) }
        }
    }

    @Test func parsesAdbFailureCodes() {
        #expect(PhoneAppCommands.failureReason("Performing Streamed Install\nadb: failed to install /x.apk: Failure [INSTALL_FAILED_UPDATE_INCOMPATIBLE: Package com.x signatures do not match]")
            == "A version signed with a different key is installed; uninstall it first")
        #expect(PhoneAppCommands.failureReason("Failure [DELETE_FAILED_INTERNAL_ERROR]") == "The phone refused to uninstall this app")
        #expect(PhoneAppCommands.failureReason("Failure [INSTALL_FAILED_SOMETHING_NEW]") == "INSTALL_FAILED_SOMETHING_NEW")
        #expect(PhoneAppCommands.failureReason("Performing Streamed Install\nSuccess") == nil)
        #expect(PhoneAppCommands.failureReason("Failure []") == nil)
    }
}

@Suite struct AppOpeningTests {
    /// `monkey` ends with 252 when the app has no icon in the launcher.
    @Test func theReasonIsTheRealOne() {
        #expect(AppOpening.failure(status: 252) == "This app has no screen to open on the phone.")
        #expect(AppOpening.failure(status: 1).contains("the cable, or Screen over Wi-Fi"))
        #expect(AppOpening.failure(status: -1).contains("did not answer"))
    }
}
