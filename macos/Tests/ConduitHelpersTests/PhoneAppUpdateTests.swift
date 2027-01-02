import ConduitHelpers
import Testing

@Suite struct PhoneAppUpdateTests {
    @Test func olderOnlyBetweenReleases() {
        let isOlder = PhoneAppUpdate.isOlder
        #expect(isOlder("2026.12.27", "2027.01.03"))
        #expect(isOlder("2026.12.08", "2026.12.27"))
        #expect(isOlder("2027.01.03", "2027.01.03.2"), "the second one of a day")
        #expect(isOlder("2027.01.03.9", "2027.01.03.10"), "numbers, not letters")
        #expect(!isOlder("2027.01.03", "2027.01.03"))
        #expect(!isOlder("2027.01.03", "2026.12.27"), "the phone has the newer one")
        #expect(!isOlder("0.1.0", "2027.01.03"), "a build made at home")
        #expect(!isOlder("2026.12.27", "0.1.0"))
        #expect(!isOlder("", "2027.01.03"))
        #expect(!isOlder("2026.12.27-beta", "2027.01.03"))
    }

    @Test func aButtonOnlyWhereItCanWork() {
        #expect(PhoneAppUpdate.none.line(canReach: true, onCable: true) == nil)
        #expect(PhoneAppUpdate.offer.line(canReach: true, onCable: false)?.action == .update)
        let far = PhoneAppUpdate.offer.line(canReach: false, onCable: false)
        #expect(far?.button == nil && far?.action == nil)
        #expect(far?.text.hasSuffix("Plug the phone in to update it.") == true)
        #expect(PhoneAppUpdate.otherKey.line(canReach: true, onCable: true)?.action == .replace)
        #expect(PhoneAppUpdate.otherKey.line(canReach: true, onCable: false)?.button == nil, "Wi-Fi goes through the app that is taken off")
        #expect(PhoneAppUpdate.replaceFailed("x").line(canReach: false, onCable: false)?.action == .replace,
                "without the old app the phone no longer counts as plugged in")
        for busy in [PhoneAppUpdate.updating, .replacing] {
            let line = busy.line(canReach: true, onCable: true)
            #expect(busy.isBusy && line?.isBusy == true && line?.button == nil)
        }
    }

    @Test func whatAdbSaid() {
        func after(_ output: String?, _ ok: Bool, late: Bool = false, overWifi: Bool = false) -> PhoneAppUpdate? {
            PhoneAppUpdate.afterInstall(output: output, succeeded: ok, timedOut: late, overWifi: overWifi)
        }
        #expect(after("Performing Streamed Install\nSuccess\n", true) == nil)
        #expect(after("adb: failed to install x.apk: Failure [INSTALL_FAILED_UPDATE_INCOMPATIBLE: Existing package com.conduit.companion "
                + "signatures do not match newer version; ignoring!]", false) == .otherKey)
        #expect(after("Failure [INSTALL_FAILED_INSUFFICIENT_STORAGE]", false) == .failed("Not enough storage on the phone."))
        #expect(after("error: closed", false, overWifi: true) == nil, "the old app ended, and adb's way with it")
        guard case .failed = after("error: closed", false), case .failed = after("", false, late: true), case .failed = after(nil, false) else {
            Issue.record("must fail"); return
        }
    }
}
