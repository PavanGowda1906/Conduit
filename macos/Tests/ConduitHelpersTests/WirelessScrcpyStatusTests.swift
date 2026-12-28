import Testing
@testable import ConduitHelpers

/// The same cases as the Linux app's `StatusInputs` tests.
@Suite struct WirelessScrcpyStatusTests {
    private func status(_ change: (inout WirelessScrcpyStatus) -> Void = { _ in }) -> WirelessScrcpyStatus {
        var s = WirelessScrcpyStatus()
        s.tunnelActive = true
        s.supported = true
        s.peerKnown = true
        change(&s)
        return s
    }

    @Test func theMenuSaysWhatThePressDoes() {
        #expect(status { $0.usbAttached = true }.menuTitle == "Arm Wireless scrcpy (via USB)")
        let air = status { $0.onWifi = true; $0.knownPhone = true }
        #expect(air.menuTitle == "Arm Wireless scrcpy (over Wi-Fi)" && air.canArm && !air.offersDisarm)
        let paired = status { $0.onWifi = true }
        #expect(paired.canArm && paired.detail.contains("Wireless debugging"), "paired again: without the cable too")
        #expect(status { $0.onWifi = true; $0.enabled = true }.label == "Not armed yet")
        #expect(!status().canArm, "neither the cable nor Wi-Fi")
        let again = status { $0.enabled = true; $0.rememberedPort = 5555; $0.usbAttached = true }
        #expect(again.menuTitle == "Re-arm Wireless scrcpy (via USB)" && again.armLabel == "Re-arm via USB")
        let armed = status { $0.enabled = true; $0.armedPort = 5555 }
        #expect(armed.menuTitle == "Disarm Wireless scrcpy" && armed.canDisarm && armed.offersDisarm, "without the cable too")
        #expect(status { $0.busy = "Arming…"; $0.armedPort = 5555 }.menuTitle == "Arming…")
    }

    // Android 9 and 10 have no Wireless debugging: nobody is sent to look for it.
    @Test func anOldAndroidIsArmedWithTheCable() {
        for known in [true, false] {
            for (enabled, port, disarmed) in [(false, nil, false), (true, nil, false), (true, 5555, false), (true, nil, true)] as [(Bool, UInt16?, Bool)] {
                let s = status { $0.cableOnly = true; $0.onWifi = true; $0.knownPhone = known; $0.enabled = enabled; $0.rememberedPort = port; $0.userDisarmed = disarmed }
                #expect(!s.detail.contains("Wireless debugging"), "\(s.detail)")
                #expect(s.canArm == disarmed && (disarmed || s.menuTitle.hasSuffix("(via USB)")), "\(s.detail)")
            }
        }
        #expect(status { $0.cableOnly = true; $0.onWifi = true; $0.enabled = true }.label == "Needs cable once")
        #expect(status { $0.cableOnly = true; $0.usbAttached = true; $0.enabled = true }.detail == "Plugged in: arming by itself…")
    }

    @Test func onlyAPortOfOnesOwnIsClosed() {
        let own = status { $0.rememberedPort = 50_123; $0.usbAttached = true }
        #expect(own.portMayBeOpen && own.offersDisarm && own.canDisarm && own.menuTitle == "Close Phone adb Port")
        #expect(own.label == "Off on phone")
        let shared = status { $0.rememberedPort = WirelessScrcpy.sharedPort; $0.usbAttached = true }
        #expect(!shared.portMayBeOpen && !shared.offersDisarm && !shared.canDisarm && shared.label == "Off")
        #expect(shared.menuTitle == "Arm Wireless scrcpy (via USB)")
        #expect(!WirelessScrcpyStatus.disarmHelp.contains("Closes"))
    }

    @Test func aDisarmIsNotCalledArming() {
        #expect(status { $0.enabled = true; $0.usbAttached = true }.detail == "Plugged in: arming by itself…")
        #expect(status { $0.enabled = true; $0.usbAttached = true; $0.userDisarmed = true }.detail == "Disarmed. Press Arm to turn it on again.")
        #expect(status { $0.enabled = true; $0.onWifi = true; $0.knownPhone = true; $0.userDisarmed = true }.detail.contains("no cable needed"))
        #expect(status { $0.enabled = true; $0.userDisarmed = true }.detail == "Disarmed. Plug the phone in to turn it on again.")
        #expect(status { $0.enabled = true; $0.usbAttached = true; $0.userDisarmed = true; $0.armedPort = 5555 }.detail.hasPrefix("Armed."))
    }

    @Test func labelsInOrder() {
        var s = WirelessScrcpyStatus()
        #expect(s.label == "Phone offline" && !s.canToggle)
        s.tunnelActive = true
        #expect(s.label == "Checking phone…")
        s.peerKnown = true
        #expect(s.label == "Update phone app")
        s.supported = true
        #expect(s.label == "Off")
        s.enabled = true
        #expect(s.label == "Needs cable once")
        s.rememberedPort = 5555
        #expect(s.label == "Re-arm needed")
        s.usbAttached = true
        #expect(s.label == "Ready to re-arm")
        s.armedPort = 5555
        #expect(s.label == "Armed · port 5555")
        s.bridgeReady = true
        #expect(s.label == "Connected · encrypted")
        s.busy = "Disarming…"
        #expect(s.label == "Disarming…")
    }
}
