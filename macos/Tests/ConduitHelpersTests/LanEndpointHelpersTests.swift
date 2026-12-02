import Testing
import Foundation
@testable import ConduitHelpers

struct LanEndpointHelpersTests {
    @Test func validatesPrivateAndLinkLocalHostsOnly() {
        for good in ["10.0.0.5", "172.16.0.1", "172.31.255.1", "192.168.43.1", "169.254.1.2", "fc00::1", "fd12::1", "fe80::1%en0"] {
            #expect(LanEndpointHelpers.isAllowedPeerHost(good))
        }
        for bad in ["", "127.0.0.1", "::1", "0.0.0.0", "8.8.8.8", "172.15.0.1", "172.32.0.1", "100.64.0.1", "2001:4860:4860::8888", "evil.example"] {
            #expect(!LanEndpointHelpers.isAllowedPeerHost(bad))
        }
        #expect(LanEndpointHelpers.isAllowedPeerHost("127.0.0.1", allowLoopback: true))
    }

    @Test func parsesAndMatchesTxtRecordsStrictly() {
        let fields = ["v=3", "id=deadbeefcafebabe0123456789abcdef"]
        var raw = Data()
        for f in fields {
            let bytes = Data(f.utf8)
            raw.append(UInt8(bytes.count))
            raw.append(bytes)
        }
        let txt = LanEndpointHelpers.parseTxtRecord(raw)
        #expect(txt["v"] == "3")
        #expect(txt["id"] == "deadbeefcafebabe0123456789abcdef")
        #expect(LanEndpointHelpers.matchesPairedTxtRecord(txt, pairedPeerId: "deadbeefcafebabe0123456789abcdef"))
        #expect(!LanEndpointHelpers.matchesPairedTxtRecord(txt, pairedPeerId: "wrong-peer"))
        #expect(!LanEndpointHelpers.matchesPairedTxtRecord(["v": "2", "id": "deadbeefcafebabe0123456789abcdef"], pairedPeerId: "deadbeefcafebabe0123456789abcdef"))
    }

    @Test func hotspotGatewayUsedOnlyWhenPairedAndNoBonjourAnswered() {
        // Unpaired -> empty even with gateway & lastKnown.
        #expect(
            LanEndpointHelpers.buildCandidates(
                isPaired: false,
                bonjourEndpoints: [.init(host: "192.168.1.42", port: 27777)],
                lastKnownHost: "192.168.1.42",
                wifiGatewayHost: "192.168.43.1"
            ).isEmpty
        )

        // Paired + Bonjour answered -> Bonjour (IPv4 first), plus lastKnown, NOT gateway.
        let withBonjour = LanEndpointHelpers.buildCandidates(
            isPaired: true,
            bonjourEndpoints: [
                .init(host: "fe80::1", port: 27777),
                .init(host: "192.168.1.42", port: 27777),
            ],
            lastKnownHost: "192.168.1.50",
            wifiGatewayHost: "192.168.43.1"
        )
        #expect(withBonjour == [
            .init(host: "192.168.1.42", port: 27777),
            .init(host: "fe80::1", port: 27777),
            .init(host: "192.168.1.50", port: 27777),
        ])

        // Paired + no Bonjour answered (e.g. Android Mobile Hotspot) -> lastKnown + gateway!
        let hotspot = LanEndpointHelpers.buildCandidates(
            isPaired: true,
            bonjourEndpoints: [],
            lastKnownHost: "192.168.1.42",
            wifiGatewayHost: "192.168.43.1"
        )
        #expect(hotspot == [
            .init(host: "192.168.1.42", port: 27777),
            .init(host: "192.168.43.1", port: 27777),
        ])

        // Public IPs stripped from all inputs.
        let filtered = LanEndpointHelpers.buildCandidates(
            isPaired: true,
            bonjourEndpoints: [.init(host: "8.8.8.8", port: 27777)],
            lastKnownHost: "1.1.1.1",
            wifiGatewayHost: "192.168.43.1"
        )
        #expect(filtered == [.init(host: "192.168.43.1", port: 27777)])
    }

    @Test func ranksLocalPrivateInterfacesPreferringWifiAndSupportingTetherBridge() {
        let ranked = LanEndpointHelpers.selectPreferredLocalInterfaces(
            interfaces: [
                ("lo0", "127.0.0.1"),
                ("awdl0", "169.254.99.1"),
                ("utun9", "100.64.10.2"), // CGNAT VPN -> rejected
                ("utun4", "10.40.50.245"), // USB tether -> allowed fallback
                ("bridge100", "192.168.2.1"),
                ("en5", "172.16.10.2"),
                ("en0", "192.168.1.15"),
            ],
            wifiInterfaceNames: ["en0"]
        )
        #expect(ranked == [
            .init(name: "en0", ip: "192.168.1.15"),
            .init(name: "en5", ip: "172.16.10.2"),
            .init(name: "bridge100", ip: "192.168.2.1"),
            .init(name: "utun4", ip: "10.40.50.245"),
        ])

        // Supports USB-tether/bridge when en0 Wi-Fi is inactive/absent.
        let tetherOnly = LanEndpointHelpers.selectPreferredLocalInterfaces(
            interfaces: [("utun4", "10.40.50.245")]
        )
        #expect(tetherOnly == [.init(name: "utun4", ip: "10.40.50.245")])
    }

    @Test func rendersCrispScaledQrCgImage() {
        let uri = "conduit://pair?v=1&host=192.168.1.15&port=54321&tok=" +
            String(repeating: "a", count: 64) +
            "&fp=" +
            String(repeating: "b", count: 64) +
            "&name=MacBook%20Pro"
        let cg = QrCodeRenderer.makeCGImage(from: uri, scale: 10.0)
        #expect(cg != nil)
        #expect((cg?.width ?? 0) >= 200)
        #expect((cg?.height ?? 0) >= 200)
        #expect(cg?.width == cg?.height)
    }
}
