import ConduitHelpers
import Foundation
import Testing

@Suite struct WirelessScrcpyHelpersTests {
    /// 5555 is shared with Shizuku (approved 2026-12-12); the dynamic range stays valid for older arms.
    @Test func armedPortsAreTheSharedPortOrTheDynamicRange() {
        #expect(WirelessScrcpy.isValidArmedPort(WirelessScrcpy.sharedPort))
        #expect(WirelessScrcpy.sharedPort == 5555)
        for bad: UInt16 in [0, 5037, 5554, 5556, 27777, 49151] {
            #expect(!WirelessScrcpy.isValidArmedPort(bad), "\(bad)")
        }
        #expect(WirelessScrcpy.isValidArmedPort(49152))
        #expect(WirelessScrcpy.isValidArmedPort(65535))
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

    /// Arm the shared port; reuse it when adbd already listens there (no adbd restart). An older
    /// Conduit's random port moves to the shared one so Shizuku can start too.
    @Test func armPlanTargetsTheSharedPort() {
        #expect(WirelessScrcpy.armPlan(currentTcpPort: nil) == .rearm(5555))
        #expect(WirelessScrcpy.armPlan(currentTcpPort: 5555) == .reuse(5555))
        #expect(WirelessScrcpy.armPlan(currentTcpPort: 64946) == .rearm(5555))
    }

    /// Disarm never closes the shared port (Shizuku needs it); a port Conduit owned alone closes.
    @Test func disarmLeavesTheSharedPortOpen() {
        #expect(!WirelessScrcpy.disarmClosesPort(5555))
        #expect(WirelessScrcpy.disarmClosesPort(64946))
        #expect(WirelessScrcpy.disarmClosesPort(nil))
    }

    @Test func readsThePersistedPort() {
        #expect(WirelessScrcpy.persistedPortHolds("5555\n"))
        #expect(!WirelessScrcpy.persistedPortHolds("\n"))
        #expect(!WirelessScrcpy.persistedPortHolds("0"))
        #expect(!WirelessScrcpy.persistedPortHolds("64946"))
    }

    @Test func autoArmsOncePerPlugInUnlessAlreadyArmed() {
        func arm(_ autoArm: Bool = true, tunnel: Bool = true, supported: Bool = true, usb: String? = "S1",
                 tried: Bool = false, enabled: Bool = false, port: UInt16? = nil) -> Bool {
            WirelessScrcpy.shouldAutoArm(autoArm: autoArm, tunnelActive: tunnel, supported: supported, usbSerial: usb,
                                         alreadyTriedThisPlug: tried, enabled: enabled, armedPort: port)
        }
        #expect(arm())                                   // switched off by a re-pairing: arm
        #expect(arm(enabled: true))                      // on, but the phone restarted (no port)
        #expect(arm(enabled: true, port: 64946))         // an older random port: move to 5555
        #expect(!arm(enabled: true, port: 5555))         // already armed on the shared port
        #expect(!arm(false))                             // the user turned Wireless scrcpy off
        #expect(!arm(tried: true))                       // once per plug-in
        #expect(!arm(usb: nil))
        #expect(!arm(tunnel: false))
        #expect(!arm(supported: false))
    }

    /// 2026-12-28: the window a phone's PIN was typed in closed right after pairing.
    @Test func armingByItselfNeverClosesAWindow() {
        #expect(WirelessScrcpy.armWaits(.rearm(5555), byItself: true, windowOpen: true))
        #expect(!WirelessScrcpy.armWaits(.rearm(5555), byItself: true, windowOpen: false))
        #expect(!WirelessScrcpy.armWaits(.rearm(5555), byItself: false, windowOpen: true)) // the user's own click
        #expect(!WirelessScrcpy.armWaits(.reuse(5555), byItself: true, windowOpen: true)) // nothing restarts
    }

    /// `adb tcpip` restarts adbd mid-arm and the phone reads as unplugged: the guard must survive
    /// that, or a failure after the restart would re-arm (and restart adbd) in a loop.
    @Test func theArmsOwnAdbdRestartKeepsTheOncePerPlugGuard() {
        // Mid-arm: the watcher briefly reports no USB phone.
        #expect(WirelessScrcpy.autoArmGuard(tried: "S1", usbSerial: nil, busy: true) == "S1")
        // The arm failed after the restart; the phone is back: still tried, so no second arm.
        let afterFailure = WirelessScrcpy.autoArmGuard(tried: "S1", usbSerial: "S1", busy: false)
        #expect(!WirelessScrcpy.shouldAutoArm(autoArm: true, tunnelActive: true, supported: true, usbSerial: "S1",
                                              alreadyTriedThisPlug: afterFailure == "S1", enabled: true, armedPort: nil))
        // A real unplug (nothing running) clears it; the next plug-in arms again.
        #expect(WirelessScrcpy.autoArmGuard(tried: "S1", usbSerial: nil, busy: false) == nil)
    }

    @Test func readsTheSerialFromTheWirelessDebuggingInstance() {
        #expect(WirelessScrcpy.serialFromTlsInstance("adb-TESTSERIAL01-ABC123") == "TESTSERIAL01")
        #expect(WirelessScrcpy.serialFromTlsInstance("adb-R5CT-12AB-a1b2c3") == "R5CT-12AB")
        for bad in ["", "adb-", "adb--x", "adb-NODASH", "foo-SERIAL-x", "adb-bad serial-x", "adb-a;b-x"] {
            #expect(WirelessScrcpy.serialFromTlsInstance(bad) == nil, "\(bad)")
        }
    }

    @Test func parsesDnsSdBrowseAndLookup() {
        let browse = """
        Browsing for _adb-tls-connect._tcp.local.
        DATE: ---Sat 12 Dec 2026---
        18:42:01.975  ...STARTING...
        Timestamp     A/R    Flags  if Domain               Service Type         Instance Name
        18:42:01.975  Add        2  11 local.               _adb-tls-connect._tcp. adb-TESTSERIAL01-ABC123
        18:42:09.001  Rmv        0  11 local.               _adb-tls-connect._tcp. adb-OLD-AAAAAA
        18:42:10.001  Add        2  11 local.               _adb-tls-connect._tcp. bad;name
        """
        #expect(WirelessScrcpy.parseTlsBrowse(browse) == ["adb-TESTSERIAL01-ABC123"])
        #expect(WirelessScrcpy.serialFromTlsInstance(WirelessScrcpy.parseTlsBrowse(browse)[0]) == "TESTSERIAL01")
        let lookup = """
        Lookup adb-TESTSERIAL01-ABC123._adb-tls-connect._tcp.local.
        18:49:06.123  adb-TESTSERIAL01-ABC123._adb-tls-connect._tcp.local. can be reached at Android.local.:39509 (interface 11)
        """
        #expect(WirelessScrcpy.parseTlsLookupPort(lookup) == 39509)
        #expect(WirelessScrcpy.parseTlsLookupPort("Lookup x\n") == nil)
        #expect(WirelessScrcpy.parseTlsLookupPort("x can be reached at host.local.:0 (interface 11)") == nil)
    }

    /// The phone registered again while its old entry was still known: Android adds " (2)" to the new one, and the
    /// old name keeps a port nobody listens on.
    @Test func readsTheNameAPhoneGetsWhenItAnnouncesItselfAgain() {
        #expect(WirelessScrcpy.serialFromTlsInstance("adb-TESTSERIAL01-ABC123 (2)") == "TESTSERIAL01")
        #expect(WirelessScrcpy.serialFromTlsInstance("adb-R5CT-12AB-a1b2c3 (11)") == "R5CT-12AB")
        for bad in ["adb-TESTSERIAL01-ABC123 (2) x", "adb-TESTSERIAL01-ABC123 (x)", "adb-TESTSERIAL01-ABC123 ()",
                    "adb-TESTSERIAL01-ABC123(2)", "adb-TESTSERIAL01-ABC123 (2222)", "adb-a;b-x (2)", " (2)"] {
            #expect(WirelessScrcpy.serialFromTlsInstance(bad) == nil, "\(bad)")
        }
        let browse = """
        Timestamp     A/R    Flags  if Domain               Service Type         Instance Name
         7:25:03.835  Add        3  23 local.               _adb-tls-connect._tcp. adb-TESTSERIAL01-ABC123
         7:25:03.835  Add        3  23 local.               _adb-tls-connect._tcp. adb-TESTSERIAL01-ABC123 (2)
         7:25:03.835  Add        3  11 local.               _adb-tls-connect._tcp. adb-TESTSERIAL01-ABC123
         7:25:03.835  Add        2  11 local.               _adb-tls-connect._tcp. adb-TESTSERIAL01-ABC123 (2)
         7:25:03.836  Add        2  11 local.               _adb-tls-connect._tcp. adb-GONE-AAAAAA
         7:25:03.836  Add        2  11 local.               _adb-tls-connect._tcp. adb-OTHER-BBBBBB
         7:25:03.836  Add        2  11 local.               _adb-tls-connect._tcp. bad;name (2)
         7:25:04.001  Rmv        0  11 local.               _adb-tls-connect._tcp. adb-GONE-AAAAAA
        """
        // Each once, what left is left out, and the newest entry of a phone first.
        #expect(WirelessScrcpy.tlsInstances(browse, serial: "TESTSERIAL01")
            == ["adb-TESTSERIAL01-ABC123 (2)", "adb-TESTSERIAL01-ABC123"])
        #expect(WirelessScrcpy.tlsInstances(browse, serial: "GONE") == [])
        #expect(WirelessScrcpy.tlsInstances(browse, serial: "NOBODY") == [])
        // A phone paired since the last arm: every entry that names a serial.
        #expect(Set(WirelessScrcpy.tlsInstances(browse, serial: nil))
            == ["adb-TESTSERIAL01-ABC123 (2)", "adb-TESTSERIAL01-ABC123", "adb-OTHER-BBBBBB"])
        let lookup = #" 7:30:00.1  adb-TESTSERIAL01-ABC123\032(2)._adb-tls-connect._tcp.local. can be reached at Android.local.:35701 (interface 11)"#
        #expect(WirelessScrcpy.parseTlsLookupPort(lookup) == 35701)
    }

    /// Paired again: the serial is forgotten, so only the authenticated tunnel's address says which phone it is.
    @Test func aPhoneWithoutAKnownSerialIsFoundAtTheTunnelsAddress() {
        typealias Service = WirelessScrcpy.TlsService
        let new = Service(instance: "adb-MINE-AAAAAA (2)", port: 40_001, addresses: ["192.168.1.5"])
        let old = Service(instance: "adb-MINE-AAAAAA", port: 40_002, addresses: ["192.168.1.5"])
        let other = Service(instance: "adb-OTHER-BBBBBB", port: 40_003, addresses: ["192.168.1.6"])
        let found = WirelessScrcpy.tlsServices([new, old, other], at: "192.168.1.5")
        #expect(found?.serial == "MINE" && found?.ports == [40_001, 40_002])
        #expect(WirelessScrcpy.tlsServices([other], at: "192.168.1.5") == nil, "someone else's phone")
        #expect(WirelessScrcpy.tlsServices([], at: "192.168.1.5") == nil)
        // A second serial at that address: nobody can tell, so neither.
        let claims = Service(instance: "adb-FAKE-CCCCCC", port: 40_004, addresses: ["192.168.1.5"])
        #expect(WirelessScrcpy.tlsServices([new, claims], at: "192.168.1.5") == nil)
        let nameless = Service(instance: "adb-NODASH", port: 40_005, addresses: ["192.168.1.5"])
        #expect(WirelessScrcpy.tlsServices([nameless], at: "192.168.1.5") == nil)
    }

    @Test func readsWhetherConduitIsOnThePhone() {
        #expect(WirelessScrcpy.isInstalled("package:/data/app/x/base.apk\n"))
        #expect(!WirelessScrcpy.isInstalled(""))
        #expect(!WirelessScrcpy.isInstalled("error: device offline"))
    }

    @Test func rearmsOverWirelessDebuggingWithBackoff() {
        let t0 = Date(timeIntervalSince1970: 1_000_000)
        func go(usb: Bool = false, port: UInt16? = nil, refused: Bool = false, wifi: Bool = true, searching: Bool = false,
                next: Date = .distantPast, now: Date = Date(timeIntervalSince1970: 1_000_000), enabled: Bool = true,
                macArmed: Bool = true, userDisarmed: Bool = false) -> Bool {
            WirelessScrcpy.shouldRearmViaWirelessDebugging(autoArm: true, tunnelActive: true, onWifi: wifi, supported: true,
                                                           enabled: enabled, armedPort: port, switchRefused: refused,
                                                           macArmed: macArmed, userDisarmed: userDisarmed,
                                                           usbPresent: usb, searching: searching,
                                                           nextTryAt: next, now: now)
        }
        #expect(go())
        // Switch on, no port held (turned off and on away from the cable): armed over Wi-Fi too.
        #expect(go(macArmed: false))
        // The user pressed Disarm: never re-armed behind their back.
        #expect(!go(macArmed: false, userDisarmed: true))
        // Armed, but adbd no longer serves the port (someone ran `adb usb`): repaired too.
        #expect(WirelessScrcpy.shouldRearmViaWirelessDebugging(
            autoArm: true, tunnelActive: true, onWifi: true, supported: true, enabled: true, armedPort: 5555,
            bridgeBroken: true, macArmed: true, usbPresent: false, searching: false,
            nextTryAt: .distantPast, now: Date()))
        #expect(!go(usb: true))          // on the cable: the USB auto-arm does it
        #expect(!go(port: 5555))         // still armed
        #expect(!go(wifi: false))
        #expect(!go(searching: true))
        // A new pairing switches the phone's side off: armed all the same, as on the cable.
        #expect(go(enabled: false, macArmed: false))
        #expect(!go(refused: true, enabled: false))   // the phone's own kill switch said no
        #expect(go(refused: true))                    // allowed again on the phone
        #expect(!go(next: t0.addingTimeInterval(30), now: t0))
        #expect(go(next: t0, now: t0))
        #expect(WirelessScrcpy.wirelessDebuggingBackoff(misses: 0) == 10)
        #expect(WirelessScrcpy.wirelessDebuggingBackoff(misses: 1) == 10)
        #expect(WirelessScrcpy.wirelessDebuggingBackoff(misses: 2) == 30)
        #expect(WirelessScrcpy.wirelessDebuggingBackoff(misses: 3) == 120)
        #expect(WirelessScrcpy.wirelessDebuggingBackoff(misses: 4) == 300)
        #expect(WirelessScrcpy.wirelessDebuggingBackoff(misses: 9) == 600)
    }

    @Test func rearmsWithoutTheCableOnlyWhenThePortPersists() {
        func go(persistent: Bool = true, wifi: Bool = true, port: UInt16? = nil, known: Bool = true,
                tried: Bool = false, enabled: Bool = true, autoArm: Bool = true) -> Bool {
            WirelessScrcpy.shouldRearmWithoutCable(autoArm: autoArm, tunnelActive: true, onWifi: wifi, supported: true,
                                                   enabled: enabled, armedPort: port, knownPhone: known,
                                                   persistent: persistent, alreadyTriedThisConnection: tried)
        }
        #expect(go())
        #expect(!go(persistent: false))   // adbd won't be listening after the reboot
        #expect(!go(wifi: false))          // on the cable: auto-arm handles it
        #expect(!go(port: 5555))           // still armed
        #expect(!go(known: false))         // never armed from this Mac
        #expect(!go(tried: true))
        #expect(!go(enabled: false))       // the phone's switch is off
        #expect(!go(autoArm: false))
    }

    @Test func idleAutoDisarmIsOffByDefaultAndTimed() {
        let start = Date(timeIntervalSince1970: 1_000_000)
        #expect(IdleAutoDisarm.allCases.first == .off)
        #expect(!IdleAutoDisarm.off.isDue(lastActivity: start, now: start.addingTimeInterval(365 * 86_400)))
        #expect(!IdleAutoDisarm.thirtyMinutes.isDue(lastActivity: start, now: start.addingTimeInterval(29 * 60)))
        #expect(IdleAutoDisarm.thirtyMinutes.isDue(lastActivity: start, now: start.addingTimeInterval(30 * 60)))
        #expect(!IdleAutoDisarm.twoHours.isDue(lastActivity: start, now: start.addingTimeInterval(119 * 60)))
        #expect(IdleAutoDisarm.twoHours.isDue(lastActivity: start, now: start.addingTimeInterval(120 * 60)))
        #expect(IdleAutoDisarm.allCases.map(\.label) == ["Never", "30 min", "2 h"])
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
        #expect(route(usb: false, wifi: true, bridge: false) == .unavailable(PhoneStreamRoute.bridgeNeededHint))
        // Without scrcpy installed, Wi-Fi falls back to the native stream rather than failing.
        #expect(route(usb: false, wifi: true, bridge: true, scrcpy: false) == .unavailable("scrcpy is missing on the Mac"))
        #expect(PhoneStreamRoute.choose(tunnelActive: false, wifiRoute: false, usbAdbAttached: false,
                                        scrcpyAvailable: true, bridgeReady: true) == .unavailable("Connect your phone"))
        #expect(PhoneStreamRoute.bridgeScrcpy.isScrcpy)
        #expect(PhoneStreamRoute.usbScrcpy.isScrcpy)
        #expect(!PhoneStreamRoute.wirelessH264.isScrcpy)
    }

    @Test func parsesTheWirelessDebuggingHostAndItsIPv4() {
        let lookup = """
        Lookup adb-TESTSERIAL01-ABC123._adb-tls-connect._tcp.local.
        18:49:06.123  adb-TESTSERIAL01-ABC123._adb-tls-connect._tcp.local. can be reached at Android.local.:39509 (interface 11)
        """
        #expect(WirelessScrcpy.parseTlsLookupHost(lookup) == "Android.local.")
        #expect(WirelessScrcpy.parseTlsLookupHost("x can be reached at a;b.local.:1 (interface 1)") == nil)
        let addr = """
        Timestamp     A/R  Flags         IF  Hostname                               Address                                      TTL
        10:23:14.896  Add  40000002      11  Android.local.                         192.168.0.20                                 120
        10:23:14.897  Add  40000002      11  Android.local.                         192.168.0.20                                 120
        10:23:14.898  Rmv  40000002      11  Android.local.                         192.168.0.9                                  120
        """
        #expect(WirelessScrcpy.parseAddrInfoIPv4(addr) == ["192.168.0.20"])
        #expect(WirelessScrcpy.parseAddrInfoIPv4("nothing") == [])
    }
}
