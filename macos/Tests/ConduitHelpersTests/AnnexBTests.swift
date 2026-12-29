import Foundation
import Testing
@testable import ConduitHelpers

struct AnnexBTests {
    private let sps: [UInt8] = [0x67, 0x42, 0xC0, 0x1F, 0xDA, 0x01, 0x40]
    private let pps: [UInt8] = [0x68, 0xCE, 0x3C, 0x80]
    private let idr: [UInt8] = [0x65, 0x88, 0x84, 0x00, 0x33]
    private let slice: [UInt8] = [0x41, 0x9A, 0x02]

    @Test func splitsFourAndThreeByteStartCodes() {
        let stream = Data([0, 0, 0, 1] + sps + [0, 0, 1] + pps + [0, 0, 0, 1] + idr)
        let nals = AnnexB.split(stream)
        #expect(nals.map(\.type) == [.sps, .pps, .idr])
        #expect(nals[0].data == Data(sps))
        #expect(nals[1].data == Data(pps))
        #expect(nals[2].data == Data(idr))
        let ps = AnnexB.parameterSets(in: nals)
        #expect(ps?.sps == Data(sps) && ps?.pps == Data(pps))
        #expect(AnnexB.containsIDR(nals))
    }

    @Test func convertsToLengthPrefixedAvccWithoutParameterSets() {
        let stream = Data([0, 0, 0, 1, 0x09, 0xF0] + [0, 0, 0, 1] + sps + [0, 0, 0, 1] + pps + [0, 0, 1] + idr + [0, 0, 1] + slice)
        let avcc = AnnexB.avcc(stream)
        let expected = Data([0, 0, 0, 5] + idr + [0, 0, 0, 3] + slice)
        #expect(avcc == expected)
    }

    @Test func handlesGarbageEmptyUnitsAndTrailingZeros() {
        #expect(AnnexB.split(Data()).isEmpty)
        #expect(AnnexB.split(Data([1, 2, 3, 4])).isEmpty)
        // Leading junk, an empty unit, and trailing_zero_8bits before the next start code.
        let stream = Data([0xFF, 0xEE] + [0, 0, 1] + [0, 0, 1] + slice + [0, 0, 0, 0, 1] + idr + [0, 0])
        let nals = AnnexB.split(stream)
        #expect(nals.map(\.data) == [Data(slice), Data(idr)])
        #expect(AnnexB.parameterSets(in: nals) == nil)
        #expect(!AnnexB.containsIDR(AnnexB.split(Data([0, 0, 1] + slice))))
        #expect(AnnexB.avcc(Data([0, 0, 0, 1] + sps + [0, 0, 0, 1] + pps)).isEmpty)
    }

    @Test func preservesEmulationPreventionBytes() {
        // 00 00 03 inside a NAL is payload, not a start code.
        let payload: [UInt8] = [0x65, 0x00, 0x00, 0x03, 0x01, 0x7F]
        let nals = AnnexB.split(Data([0, 0, 0, 1] + payload))
        #expect(nals.count == 1 && nals[0].data == Data(payload))
    }

    @Test func geometryFitsAndMapsClicksThroughRotation() {
        let portrait = VideoGeometry(videoWidth: 1080, videoHeight: 2400, rotation: 0)
        let r = portrait.fitted(boundsWidth: 1000, boundsHeight: 1000)
        #expect(abs(r.width - 450) < 0.001 && abs(r.x - 275) < 0.001 && r.y == 0)
        let center = portrait.normalizedPoint(x: 500, y: 500, boundsWidth: 1000, boundsHeight: 1000)
        #expect(center.map { abs($0.x - 0.5) < 1e-9 && abs($0.y - 0.5) < 1e-9 } == true)
        #expect(portrait.normalizedPoint(x: 10, y: 500, boundsWidth: 1000, boundsHeight: 1000) == nil)

        // Landscape sensor shown rotated 90 degrees clockwise (upright portrait on screen).
        let cam = VideoGeometry(videoWidth: 1280, videoHeight: 720, rotation: 90)
        #expect(cam.displayWidth == 720 && cam.displayHeight == 1280)
        let topLeft = cam.normalizedPoint(x: 0, y: 0, boundsWidth: 720, boundsHeight: 1280)
        #expect(topLeft.map { $0.x == 0 && $0.y == 1 } == true)
        #expect(VideoGeometry(videoWidth: 10, videoHeight: 10, rotation: 45).rotation == 0)
    }

    @Test func theAppShowsTheCameraWhereScrcpyHasNone() {
        #expect(PhoneStreamRoute.usbScrcpy.forCamera(sdk: 30) == .wirelessH264)
        #expect(PhoneStreamRoute.bridgeScrcpy.forCamera(sdk: 28) == .wirelessH264)
        #expect(PhoneStreamRoute.usbScrcpy.forCamera(sdk: 31) == .usbScrcpy)
        #expect(PhoneStreamRoute.usbScrcpy.forCamera(sdk: nil) == .usbScrcpy)
        #expect(PhoneStreamRoute.unavailable("x").forCamera(sdk: 28) == .unavailable("x"))
    }

    @Test func routesUsbToScrcpyAndWifiToEncryptedH264() {
        #expect(PhoneStreamRoute.choose(tunnelActive: true, wifiRoute: false, usbAdbAttached: true, scrcpyAvailable: true) == .usbScrcpy)
        #expect(PhoneStreamRoute.choose(tunnelActive: true, wifiRoute: true, usbAdbAttached: true, scrcpyAvailable: true) == .usbScrcpy)
        // Off the cable without the scrcpy bridge: never the H.264 fallback, a reason instead.
        #expect(PhoneStreamRoute.choose(tunnelActive: true, wifiRoute: true, usbAdbAttached: false, scrcpyAvailable: true)
            == .unavailable(PhoneStreamRoute.bridgeNeededHint))
        #expect(PhoneStreamRoute.choose(tunnelActive: true, wifiRoute: true, usbAdbAttached: false, scrcpyAvailable: true,
                                        bridgeHint: "restarted") == .unavailable("restarted"))
        #expect(PhoneStreamRoute.choose(tunnelActive: true, wifiRoute: true, usbAdbAttached: false, scrcpyAvailable: false)
            == .unavailable("scrcpy is missing on the Mac"))
        #expect(PhoneStreamRoute.choose(tunnelActive: false, wifiRoute: false, usbAdbAttached: true, scrcpyAvailable: false) == .unavailable("scrcpy is missing on the Mac"))
        #expect(PhoneStreamRoute.choose(tunnelActive: false, wifiRoute: false, usbAdbAttached: false, scrcpyAvailable: true) == .unavailable("Connect your phone"))
        #expect(PhoneStreamRoute.usbScrcpy.subtitle(over: "USB") == "By cable")
    }

    /// The phone may be on a network cable: then "Wi-Fi" is wrong.
    @Test func theRouteIsNamedAfterWhatCarriesIt() {
        #expect(PhoneStreamRoute.bridgeScrcpy.subtitle(over: "Wi-Fi") == "Over Wi-Fi")
        #expect(PhoneStreamRoute.bridgeScrcpy.subtitle(over: "Ethernet") == "Over Ethernet")
        #expect(PhoneStreamRoute.wirelessH264.subtitle(over: "Ethernet") == "Over Ethernet, through the phone's app")
        #expect(PhoneStreamRoute.unavailable("Connect your phone").subtitle(over: "Wi-Fi") == "Connect your phone")
    }
}
