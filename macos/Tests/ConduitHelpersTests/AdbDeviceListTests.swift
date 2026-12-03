import Testing
@testable import ConduitHelpers

struct AdbDeviceListTests {
    @Test func detectsOnlyUsbDevicesInDeviceState() {
        let output = """
        * daemon not running; starting now at tcp:5037
        * daemon started successfully
        List of devices attached
        1A2B3C4D5E\tdevice
        192.168.1.42:5555\tdevice
        adb-1A2B3C-xyz._adb-tls-connect._tcp\tdevice
        9Z8Y7X\tunauthorized
        emulator-5554\toffline

        """
        #expect(AdbDeviceList.usbDeviceSerials(fromAdbDevicesOutput: output) == ["1A2B3C4D5E"])
        #expect(AdbDeviceList.hasUsbDevice(adbDevicesOutput: output))
    }

    @Test func wifiOnlyOrEmptyOutputHasNoUsbDevice() {
        #expect(!AdbDeviceList.hasUsbDevice(adbDevicesOutput: "List of devices attached\n\n"))
        #expect(!AdbDeviceList.hasUsbDevice(adbDevicesOutput: "List of devices attached\n10.0.0.7:5555\tdevice\n"))
        #expect(!AdbDeviceList.hasUsbDevice(adbDevicesOutput: ""))
    }

    @Test func longListingKeepsOnlyAndroidPhones() {
        let output = """
        List of devices attached
        TESTSERIAL00001        device usb:1318912X product:V2437i model:V2437 device:V2437 transport_id:42
        9876543210             device usb:17825792X transport_id:44
        192.168.1.5:5555       device product:x model:Pixel transport_id:9
        R5CT1234               unauthorized usb:1-1 transport_id:11

        """
        #expect(AdbDeviceList.androidUsbSerials(fromAdbDevicesLongOutput: output) == ["TESTSERIAL00001"])
        #expect(AdbDeviceList.androidUsbSerials(fromAdbDevicesLongOutput: "List of devices attached\n9876543210 device usb:1 transport_id:4\n").isEmpty)
        // The Wi-Fi bridge is a loopback TCP device: never the USB phone, so plugging the
        // cable in (not the bridge) is what switches routes back to USB.
        #expect(AdbDeviceList.androidUsbSerials(fromAdbDevicesLongOutput:
            "List of devices attached\n127.0.0.1:51234 device product:V2437i model:V2437 device:V2437 transport_id:9\n").isEmpty)
    }

    @Test func truncatesLongPeerIdsOnly() {
        #expect(AdbDeviceList.truncatedPeerId("deadbeefcafebabe0123456789abcdef") == "deadbeef…cdef")
        #expect(AdbDeviceList.truncatedPeerId("legacy-usb") == "legacy-usb")
    }

    @Test func classifiesInterfacesAndBuildsBadges() {
        let wifi: Set<String> = ["en1"]
        #expect(LanEndpointHelpers.interfaceKind(forName: "en1", wifiInterfaceNames: wifi) == .wifi)
        #expect(LanEndpointHelpers.interfaceKind(forName: "en0", wifiInterfaceNames: wifi) == .ethernet)
        #expect(LanEndpointHelpers.interfaceKind(forName: "bridge100", wifiInterfaceNames: wifi) == .bridge)
        #expect(LanEndpointHelpers.interfaceKind(forName: "utun4", wifiInterfaceNames: wifi) == .tether)
        let ep = LanEndpointHelpers.LocalInterfaceEndpoint(name: "en0", ip: "192.168.1.20")
        #expect(LanEndpointHelpers.interfaceBadge(for: ep) == "Wi-Fi (en0) · 192.168.1.20")
    }

    @Test func wifiOutranksBridgeGatewayForQrPairing() {
        let ranked = LanEndpointHelpers.selectPreferredLocalInterfaces(
            interfaces: [("bridge100", "192.168.2.1"), ("en7", "192.168.3.5"), ("en0", "192.168.1.20")],
            wifiInterfaceNames: ["en0"]
        )
        #expect(ranked.first == .init(name: "en0", ip: "192.168.1.20"))
        #expect(ranked.last == .init(name: "bridge100", ip: "192.168.2.1"))
    }
}
