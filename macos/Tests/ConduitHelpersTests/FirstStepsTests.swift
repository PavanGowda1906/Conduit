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
        #expect(PhoneMaker(usbVendor: 0x04e8) == .samsung && PhoneMaker(usbVendor: 0x2d95) == .vivo)
        #expect(PhoneMaker(usbVendor: 0x0bda) == nil, "a network adapter")
        for maker in PhoneMaker.allCases { #expect(PhoneMaker.usbDebugging(on: maker).count == 3) }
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
        #expect(FirstSteps.pairingProblem(reason: nil, triesAgain: true) == nil)
        #expect(FirstSteps.pairingProblem(reason: nil, triesAgain: false) != nil)
        #expect(FirstSteps.pairingProblem(reason: "phone_off", triesAgain: true)?.contains("turned off") == true)
    }

    @Test func whyTheInstallFailed() {
        func why(_ code: String, _ maker: PhoneMaker? = nil) -> String? {
            FirstSteps.installProblem("Performing Streamed Install\nadb: failed to install x.apk: Failure [\(code): detail]", maker: maker)
        }
        #expect(why("INSTALL_FAILED_OLDER_SDK")?.contains("Android 10") == true)
        #expect(why("INSTALL_FAILED_USER_RESTRICTED", .xiaomi)?.contains("Install via USB") == true)
        #expect(why("INSTALL_FAILED_USER_RESTRICTED")?.contains("Install via USB") == false)
        #expect(why("INSTALL_FAILED_UPDATE_INCOMPATIBLE")?.contains("Uninstall") == true)
        #expect(why("INSTALL_FAILED_INSUFFICIENT_STORAGE") == "Not enough storage on the phone.")
        #expect(FirstSteps.installProblem("Performing Streamed Install\nSuccess\n", maker: nil) == nil)
    }
}
