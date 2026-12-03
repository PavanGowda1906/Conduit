import ConduitHelpers
import Foundation
import Testing

@Suite struct WirelessScrcpyHelpersTests {
    @Test func armedPortsStayInTheDynamicRange() {
        #expect(!WirelessScrcpy.isValidArmedPort(5555))
        #expect(!WirelessScrcpy.isValidArmedPort(27777))
        #expect(!WirelessScrcpy.isValidArmedPort(49151))
        #expect(WirelessScrcpy.isValidArmedPort(49152))
        #expect(WirelessScrcpy.isValidArmedPort(65535))
        for _ in 0..<500 {
            #expect(WirelessScrcpy.isValidArmedPort(WirelessScrcpy.randomArmedPort()))
        }
    }

    @Test func bridgeSerialsAreLoopbackOnly() {
        let s = WirelessScrcpy.bridgeSerial(localPort: 51234)
        #expect(s == "127.0.0.1:51234")
        #expect(WirelessScrcpy.isBridgeSerial(s))
        // A phone's USB serial, its LAN address, adb's own port and the emulator scan range.
        for other in ["TESTSERIAL00001", "10.20.30.175:64946", "127.0.0.1:5037", "127.0.0.1:5555",
                      "127.0.0.1:5585", "127.0.0.1:0", "127.0.0.1:", "127.0.0.1:99999", "localhost:51234"] {
            #expect(!WirelessScrcpy.isBridgeSerial(other), "\(other)")
        }
    }

    @Test func parsesAdbConnectOutput() {
        #expect(WirelessScrcpy.parseConnect("connected to 127.0.0.1:51234\n") == .connected)
        #expect(WirelessScrcpy.parseConnect("already connected to 127.0.0.1:51234") == .alreadyConnected)
        #expect(WirelessScrcpy.parseConnect("failed to connect to '127.0.0.1:51234': Connection refused\n")
            == .failed("failed to connect to '127.0.0.1:51234': Connection refused"))
        #expect(WirelessScrcpy.parseConnect("") == .failed(""))
    }

    @Test func parsesTcpPortSerialAndState() {
        #expect(WirelessScrcpy.parseTcpPort("64946\n") == 64946)
        #expect(WirelessScrcpy.parseTcpPort("0\n") == nil)
        #expect(WirelessScrcpy.parseTcpPort("\n") == nil)
        #expect(WirelessScrcpy.parseTcpPort("junk") == nil)
        #expect(WirelessScrcpy.parseSerialNo("TESTSERIAL00001\n") == "TESTSERIAL00001")
        #expect(WirelessScrcpy.parseSerialNo("") == nil)
        #expect(WirelessScrcpy.parseSerialNo("a b") == nil)
        #expect(WirelessScrcpy.parseSerialNo("x;rm") == nil)
        #expect(WirelessScrcpy.parseState("device\n") == "device")
        #expect(WirelessScrcpy.parseState("unauthorized") == "unauthorized")
        #expect(WirelessScrcpy.parseState("error: device offline") == nil)
        #expect(WirelessScrcpy.didRestartInUsbMode("restarting in USB mode\n"))
        #expect(!WirelessScrcpy.didRestartInUsbMode("error: no devices/emulators found"))
    }

    /// Re-arm 5555 (or nothing) onto a fresh random port; reuse an existing dynamic-range port so
    /// arming twice never restarts adbd (which blinks USB tethering).
    @Test func armPlanReusesHighPortsAndReplaces5555() {
        #expect(WirelessScrcpy.armPlan(currentTcpPort: nil, freshPort: 50001) == .rearm(50001))
        #expect(WirelessScrcpy.armPlan(currentTcpPort: 5555, freshPort: 50001) == .rearm(50001))
        #expect(WirelessScrcpy.armPlan(currentTcpPort: 64946, freshPort: 50001) == .reuse(64946))
    }

    @Test func idleAutoDisarmIsOffByDefaultAndTimed() {
        let start = Date(timeIntervalSince1970: 1_000_000)
        #expect(IdleAutoDisarm.allCases.first == .off)
        #expect(!IdleAutoDisarm.off.isDue(lastActivity: start, now: start.addingTimeInterval(365 * 86_400)))
        #expect(!IdleAutoDisarm.thirtyMinutes.isDue(lastActivity: start, now: start.addingTimeInterval(29 * 60)))
        #expect(IdleAutoDisarm.thirtyMinutes.isDue(lastActivity: start, now: start.addingTimeInterval(30 * 60)))
        #expect(!IdleAutoDisarm.twoHours.isDue(lastActivity: start, now: start.addingTimeInterval(119 * 60)))
        #expect(IdleAutoDisarm.twoHours.isDue(lastActivity: start, now: start.addingTimeInterval(120 * 60)))
        #expect(IdleAutoDisarm.allCases.map(\.label) == ["Off", "30 min", "2 h"])
    }

    /// USB first, then the encrypted bridge, then the 7.6 H.264 fallback.
    @Test func routePriority() {
        func route(usb: Bool, wifi: Bool, bridge: Bool, scrcpy: Bool = true) -> PhoneStreamRoute {
            PhoneStreamRoute.choose(tunnelActive: true, wifiRoute: wifi, usbAdbAttached: usb,
                                    scrcpyAvailable: scrcpy, bridgeReady: bridge)
        }
        #expect(route(usb: true, wifi: true, bridge: true) == .usbScrcpy)
        #expect(route(usb: false, wifi: false, bridge: true) == .usbScrcpy)
        #expect(route(usb: false, wifi: true, bridge: true) == .bridgeScrcpy)
        #expect(route(usb: false, wifi: true, bridge: false) == .wirelessH264)
        // Without scrcpy installed, Wi-Fi falls back to the native stream rather than failing.
        #expect(route(usb: false, wifi: true, bridge: true, scrcpy: false) == .wirelessH264)
        #expect(PhoneStreamRoute.choose(tunnelActive: false, wifiRoute: false, usbAdbAttached: false,
                                        scrcpyAvailable: true, bridgeReady: true) == .unavailable("Connect your phone"))
        #expect(PhoneStreamRoute.bridgeScrcpy.isScrcpy)
        #expect(PhoneStreamRoute.usbScrcpy.isScrcpy)
        #expect(!PhoneStreamRoute.wirelessH264.isScrcpy)
        #expect(PhoneStreamRoute.bridgeScrcpy.subtitle == "Encrypted Wi-Fi scrcpy")
    }
}
