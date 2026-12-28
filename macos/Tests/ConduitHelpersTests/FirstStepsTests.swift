import Foundation
import Testing
@testable import ConduitHelpers

@Suite struct FirstStepsTests {
    private func now(_ cable: FirstSteps.Cable, _ work: FirstSteps.Work = .none, hasApp: Bool = true) -> FirstSteps.Row {
        let rows = FirstSteps(cable: cable, work: work, hasApp: hasApp).rows
        #expect(rows.map(\.step) == FirstSteps.Step.allCases)
        let current = rows.filter { $0.progress == .now }
        #expect(current.count == 1, "one thing at a time")
        #expect(rows.allSatisfy { $0.progress == .now || ($0.button == nil && $0.toDo.isEmpty) })
        return current[0]
    }

    @Test func eachStateAsksForOneThing() {
        #expect(now(.nothing(nil)).step == .plugIn && now(.nothing(nil)).toDo.count == 3)
        #expect(now(.asksForPermission).title == "Look at the phone")
        #expect(now(.checking).isBusy)
        #expect(now(.several).isProblem && now(.several).action == nil, "nothing is installed on one of several")
        #expect(now(.noAdb).action == .checkAgain)
        let app = now(.needsApp(model: "SM A057F"))
        #expect(app.step == .app && app.action == .install && app.button == "Install on SM A057F")
        #expect(now(.ready).step == .pair && now(.ready).isBusy, "pairs by itself")
    }

    @Test func theMakersOwnWay() {
        let xiaomi = now(.nothing(.xiaomi))
        #expect(xiaomi.title == "Switch on USB debugging")
        #expect(xiaomi.toDo.contains { $0.contains("Install via USB") }, "without it the phone refuses the app")
        for maker in PhoneMaker.allCases {
            #expect(PhoneMaker.usbDebugging(on: maker).count == 3 && PhoneMaker(name: maker.name) == maker, "\(maker)")
        }
    }

    /// `phone_maker.rs` has the same tests.
    @Test func theNamesDecideWhereManyMakersShareANumber() {
        #expect(PhoneMaker(usbVendor: 0x18d1, names: ["Google", "Pixel 9"]) == .google)
        #expect(PhoneMaker(usbVendor: 0x18d1, names: ["Nothing", "A065"]) == .nothing)
        #expect(PhoneMaker(usbVendor: 0x18d1, names: ["Android", "POCO M3"]) == .xiaomi, "the model tells it too")
        #expect(PhoneMaker(usbVendor: 0x0e8d, names: ["INFINIX MOBILITY LIMITED", ""]) == .tecno)
        #expect(PhoneMaker(usbVendor: 0x22d9, names: ["OnePlus", "CPH2581"]) == .oneplus)
        #expect(PhoneMaker(usbVendor: 0x22d9) == .oppo && PhoneMaker(usbVendor: 0x18d1) == nil)
        // A maker's own number is not talked over, and a computer's own parts are no phone.
        #expect(PhoneMaker(usbVendor: 0x04e8, names: ["Google"]) == .samsung && PhoneMaker(usbVendor: 0x2d95) == .vivo)
        #expect(PhoneMaker(usbVendor: 0x0bda, names: ["Realtek"]) == nil)
        #expect(PhoneMaker(usbVendor: 0x0b05, names: ["AsusTek Computer Inc."]) == nil)
        #expect(PhoneMaker(name: "realme") == .oppo && PhoneMaker(name: "HMD Global") == .nokia)
        #expect(PhoneMaker(name: "") == nil && PhoneMaker(name: "SHARP") == nil)
    }

    @Test func aPhoneSaysWhatIsInTheWay() throws {
        let off = try #require(PhoneKind("Xiaomi\nV140\n\n\n\n"))
        #expect(off.keepsAppsOut && off.switchInTheWay?.contains("Security settings") == true)
        let on = try #require(PhoneKind("Xiaomi\n\nOS2.0\n1\n1\n"))
        #expect(on.isMiui && !on.keepsAppsOut && on.switchInTheWay == nil)
        // The same phone with another Android on it has no such switches.
        let lineage = try #require(PhoneKind("Xiaomi\n\n\n\n\n"))
        #expect(!lineage.keepsAppsOut && lineage.switchInTheWay == nil)
        let oppo = try #require(PhoneKind("realme\r\n\r\n\r\n\r\n\r\n"))
        #expect(!oppo.keepsAppsOut && oppo.switchInTheWay?.contains("permission monitoring") == true)
        #expect(PhoneKind("") == nil && PhoneKind("Xiaomi\n") == nil, "half an answer is none")
        #expect(PhoneKind.arguments(serial: "S1")?.prefix(3) == ["-s", "S1", "shell"])
        #expect(PhoneKind.arguments(serial: "192.168.1.5:5555", allowBridge: true) == nil)
    }

    @Test func aSwitchInTheWayIsNamedWithAWayAroundIt() {
        for opened in [true, false] {
            let row = now(.needsApp(model: "M2010J19CI"), .needsSwitch(opened: opened))
            #expect(row.toDo[0].contains("Install via USB") && row.toDo[1].contains("Security settings"))
            #expect(row.detail.contains("open on its screen") == opened)
            #expect(row.action == .install && row.hasOtherWay)
        }
    }

    @Test func installing() {
        let phone = FirstSteps.Cable.needsApp(model: "SM A057F")
        #expect(now(phone, .installing).isBusy && now(phone, .installing).action == nil)
        // The watcher starts again after the install and can say "needs the app" or "checking" once more.
        #expect(now(phone, .installed).action == nil)
        #expect(now(.checking, .installed).step == .pair)
        let failed = now(phone, .installFailed("No space."))
        #expect(failed.isProblem && failed.detail == "No space." && failed.action == .install)
        #expect(now(phone, hasApp: false).action == .download)
        #expect(now(.needsApp(model: "")).button == "Install on your phone")
    }

    @Test func pairing() {
        #expect(now(.ready, .pairing).isBusy)
        let waits = now(.ready, .pairingWaits("Conduit is turned off on the phone."))
        #expect(waits.action == .pair && !waits.isBusy)
        let locked = now(.ready, .waitsForPin)
        #expect(locked.action == .showScreen && !locked.isBusy && !locked.isProblem)
        #expect(["RUNNING_LOCKED\n", "RUNNING_UNLOCKED\n", "Error: unknown command\n", ""].map(FirstSteps.waitsForPin) == [true, false, false, false])
        #expect(FirstSteps.pairingProblem(reason: nil, triesAgain: true) == nil)
        #expect(FirstSteps.pairingProblem(reason: nil, triesAgain: false) != nil)
        #expect(FirstSteps.pairingProblem(reason: "phone_off", triesAgain: true)?.contains("turned off") == true)
    }

    @Test func whyTheInstallFailed() {
        func said(_ code: String) -> String { "Performing Streamed Install\nadb: failed to install x.apk: Failure [\(code): detail]" }
        #expect(FirstSteps.installProblem(said("INSTALL_FAILED_OLDER_SDK"))?.contains("Android 9") == true)
        #expect(FirstSteps.installProblem(said("INSTALL_FAILED_VERIFICATION_FAILURE"))?.contains("Play Protect") == true)
        #expect(FirstSteps.installProblem(said("INSTALL_FAILED_UPDATE_INCOMPATIBLE"))?.contains("Uninstall") == true)
        #expect(FirstSteps.installProblem(said("INSTALL_FAILED_INSUFFICIENT_STORAGE")) == "Not enough storage on the phone.")
        #expect(FirstSteps.installProblem("Performing Streamed Install\nSuccess\n") == nil)
        #expect(FirstSteps.wasRefused(said("INSTALL_FAILED_USER_RESTRICTED")) && !FirstSteps.wasRefused("Success\n"))
        #expect(PhoneMaker.refusedInstall(by: .xiaomi).contains("ten seconds") && PhoneMaker.refusedInstall(by: .vivo).contains("password"))
        #expect(PhoneMaker.refusedInstall(by: nil).contains("Install via USB"))
    }
}
