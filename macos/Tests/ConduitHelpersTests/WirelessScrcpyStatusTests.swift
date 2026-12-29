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
        #expect(status { $0.usbAttached = true }.menuTitle == "Turn on screen over Wi-Fi")
        let air = status { $0.onWifi = true; $0.knownPhone = true }
        #expect(air.menuTitle == "Turn on screen over Wi-Fi" && air.armsOverWifi && air.canArm && !air.offersDisarm)
        let paired = status { $0.onWifi = true }
        #expect(paired.canArm && paired.detail.contains("Wireless debugging"), "paired again: without the cable too")
        #expect(status { $0.onWifi = true; $0.enabled = true }.label == "Not set up yet")
        #expect(!status().canArm, "neither the cable nor Wi-Fi")
        let again = status { $0.enabled = true; $0.rememberedPort = 5555; $0.usbAttached = true }
        #expect(again.menuTitle == "Turn on screen over Wi-Fi" && again.canArm && again.detail.contains("restarted"))
        let armed = status { $0.enabled = true; $0.armedPort = 5555 }
        #expect(armed.menuTitle == "Pause screen over Wi-Fi" && armed.canDisarm && armed.offersDisarm, "without the cable too")
        #expect(status { $0.busy = "Turning on…"; $0.armedPort = 5555 }.menuTitle == "Turning on…")
    }

    // Android 9 and 10 have no Wireless debugging: nobody is sent to look for it.
    @Test func anOldAndroidIsArmedWithTheCable() {
        for known in [true, false] {
            for (enabled, port, disarmed) in [(false, nil, false), (true, nil, false), (true, 5555, false), (true, nil, true)] as [(Bool, UInt16?, Bool)] {
                let s = status { $0.cableOnly = true; $0.onWifi = true; $0.knownPhone = known; $0.enabled = enabled; $0.rememberedPort = port; $0.userDisarmed = disarmed }
                #expect(!s.detail.contains("Wireless debugging"), "\(s.detail)")
                #expect(s.canArm == disarmed && (disarmed || !s.armsOverWifi), "\(s.detail)")
            }
        }
        #expect(status { $0.cableOnly = true; $0.onWifi = true; $0.enabled = true }.label == "Needs the cable once")
        #expect(status { $0.cableOnly = true; $0.usbAttached = true; $0.enabled = true }.detail == "Plugged in: turning on by itself…")
    }

    @Test func onlyAPortOfOnesOwnIsClosed() {
        let own = status { $0.rememberedPort = 50_123; $0.usbAttached = true }
        #expect(own.portMayBeOpen && own.offersDisarm && own.canDisarm && own.menuTitle == "Close the phone's adb port")
        #expect(own.label == "Off on phone")
        let shared = status { $0.rememberedPort = WirelessScrcpy.sharedPort; $0.usbAttached = true }
        #expect(!shared.portMayBeOpen && !shared.offersDisarm && !shared.canDisarm && shared.label == "Off")
        #expect(shared.menuTitle == "Turn on screen over Wi-Fi")
        #expect(!WirelessScrcpyStatus.disarmHelp.contains("Closes"))
    }

    @Test func settingsHasAButtonOnlyWhereTheSwitchIsNotEnough() {
        #expect(!status { $0.usbAttached = true }.needsTurnOn, "the switch turns it on")
        #expect(status { $0.usbAttached = true; $0.enabled = true; $0.userDisarmed = true }.needsTurnOn)
        #expect(status { $0.usbAttached = true; $0.enabled = true; $0.userDisarmed = true }.label == "Paused", "the switch stays on")
        #expect(!status { $0.usbAttached = true; $0.enabled = true; $0.armedPort = 5555 }.needsTurnOn, "it runs")
        #expect(!status { $0.enabled = true }.needsTurnOn, "it can't be turned on now")
        #expect(status { $0.usbAttached = true; $0.rememberedPort = 50_123 }.canClosePort)
        #expect(!status { $0.rememberedPort = 50_123 }.canClosePort, "that needs the cable")
        #expect(!status { $0.usbAttached = true; $0.rememberedPort = WirelessScrcpy.sharedPort }.canClosePort)
    }

    @Test func aDisarmIsNotCalledArming() {
        #expect(status { $0.enabled = true; $0.usbAttached = true }.detail == "Plugged in: turning on by itself…")
        #expect(status { $0.enabled = true; $0.usbAttached = true; $0.userDisarmed = true }.detail == "Paused. Press Turn on to use it again.")
        #expect(status { $0.enabled = true; $0.onWifi = true; $0.knownPhone = true; $0.userDisarmed = true }.detail.contains("no cable needed"))
        #expect(status { $0.enabled = true; $0.userDisarmed = true }.detail == "Paused. Plug the phone in to turn it on again.")
        #expect(status { $0.enabled = true; $0.usbAttached = true; $0.userDisarmed = true; $0.armedPort = 5555 }.detail.hasPrefix("On."))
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
        #expect(s.label == "Needs the cable once")
        s.rememberedPort = 5555
        #expect(s.label == "Phone restarted")
        s.usbAttached = true
        s.rememberedPort = nil
        #expect(s.label == "Ready to turn on")
        s.armedPort = 5555
        #expect(s.label == "On")
        s.bridgeReady = true
        #expect(s.label == "On")
        s.busy = "Turning off…"
        #expect(s.label == "Turning off…")
    }
}
