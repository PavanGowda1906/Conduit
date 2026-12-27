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
        // The rotating tag (plan 1.4): only `tagMatches` decides; wrong length or version never matches.
        let peer = "deadbeefcafebabe0123456789abcdef"
        let ok: (String) -> Bool = { $0 == "d0ea422825bae7f7" }
        #expect(LanEndpointHelpers.matchesPairedTxtRecord(["v": "3", "t": "d0ea422825bae7f7"], pairedPeerId: peer, tagMatches: ok))
        #expect(!LanEndpointHelpers.matchesPairedTxtRecord(["v": "3", "t": "0000000000000000"], pairedPeerId: peer, tagMatches: ok))
        #expect(!LanEndpointHelpers.matchesPairedTxtRecord(["v": "3", "t": "d0ea42"], pairedPeerId: peer, tagMatches: { _ in true }))
        #expect(!LanEndpointHelpers.matchesPairedTxtRecord(["v": "2", "t": "d0ea422825bae7f7"], pairedPeerId: peer, tagMatches: ok))
        #expect(!LanEndpointHelpers.matchesPairedTxtRecord(["v": "3", "t": "d0ea422825bae7f7"], pairedPeerId: peer))
    }

    @Test func hotspotGatewayIsAlwaysACandidateWhenPaired() {
        // Unpaired -> empty even with gateway & lastKnown.
        #expect(
            LanEndpointHelpers.buildCandidates(
                isPaired: false,
                bonjourEndpoints: [.init(host: "192.168.1.42", port: 27777)],
                lastKnownHost: "192.168.1.42",
                wifiGatewayHost: "192.168.43.1"
            ).isEmpty
        )

        // Paired + Bonjour answered -> Bonjour (IPv4 first), lastKnown, then the gateway too
        // (mDNS goes quiet on Android hotspots; the app appended it anyway before F-19 moved it here).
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
            .init(host: "192.168.43.1", port: 27777),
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

    /// The phone in use is away and this Mac is on another paired phone's hotspot: each wrong key counts towards
    /// that phone's lockout of this Mac (up to 15 minutes). The Linux app has the same rule.
    @Test func anotherPhonesHotspotIsNeverOfferedThisPhonesKey() {
        func hosts(_ bonjour: [String] = [], last: String?, others: Set<String>) -> [String] {
            LanEndpointHelpers.buildCandidates(
                isPaired: true, bonjourEndpoints: bonjour.map { .init(host: $0, port: 27777) },
                lastKnownHost: last, wifiGatewayHost: "192.168.43.1", otherPhoneHosts: others).map(\.host)
        }
        #expect(hosts(last: "192.168.43.7", others: ["192.168.43.1"]) == ["192.168.43.7"])
        #expect(hosts(last: "192.168.43.7", others: []) == ["192.168.43.7", "192.168.43.1"])
        // It announces itself there, or it was the hotspot itself the last time.
        #expect(hosts(["192.168.43.1"], last: nil, others: ["192.168.43.1"]) == ["192.168.43.1"])
        #expect(hosts(last: "192.168.43.1", others: ["192.168.43.1"]) == ["192.168.43.1"])
    }

    /// The way out behind the router can be another paired phone that shares its internet. It counts
    /// a wrong key and locks this Mac out after a few.
    @Test func thePhoneBehindTheRouterGetsOnlyItsOwnKey() {
        func hops(own: [String] = [], behind: String? = nil, others: Bool = true) -> [String] {
            LanEndpointHelpers.hopsForPhone(["10.7.0.1", "10.8.0.1"], peerId: "poco", ownHosts: own,
                                            phoneBehindRouter: behind, otherPhones: others)
        }
        #expect(hops() == [])
        #expect(hops(own: ["192.168.1.7"], behind: "vivo") == [])
        // The only phone there is, the one that was there before, or one that says so itself.
        #expect(hops(others: false) == ["10.7.0.1", "10.8.0.1"])
        #expect(hops(behind: "poco") == ["10.7.0.1", "10.8.0.1"])
        #expect(hops(own: ["192.168.1.7", "10.8.0.1"], behind: "vivo") == ["10.8.0.1"])
    }

    /// `sys.lan` addresses learned over USB come right after Bonjour and before the last host and
    /// the gateway, validated like every other source.
    @Test func reportedEndpointsFromThePhoneAreCandidates() {
        // The V2437 on its own hotspot: no Bonjour, the phone reports ap0, the Mac's gateway is ap0.
        let hotspot = LanEndpointHelpers.buildCandidates(
            isPaired: true,
            bonjourEndpoints: [],
            reportedEndpoints: [.init(host: "10.20.30.175", port: 27777)],
            lastKnownHost: nil,
            wifiGatewayHost: "10.20.30.175"
        )
        #expect(hotspot == [.init(host: "10.20.30.175", port: 27777)])

        // Router LAN where mDNS is blocked: the reported address is the only way in.
        let router = LanEndpointHelpers.buildCandidates(
            isPaired: true,
            bonjourEndpoints: [],
            reportedEndpoints: [.init(host: "192.168.1.42", port: 27777)],
            lastKnownHost: "192.168.1.50",
            wifiGatewayHost: "192.168.1.1"
        )
        #expect(router == [
            .init(host: "192.168.1.42", port: 27777),
            .init(host: "192.168.1.50", port: 27777),
            .init(host: "192.168.1.1", port: 27777),
        ])

        // Order with Bonjour: Bonjour, reported (deduplicated), last host, gateway.
        let mixed = LanEndpointHelpers.buildCandidates(
            isPaired: true,
            bonjourEndpoints: [.init(host: "192.168.1.42", port: 27777)],
            reportedEndpoints: [.init(host: "192.168.1.42", port: 27777), .init(host: "10.0.0.7", port: 27778)],
            lastKnownHost: "192.168.1.50",
            wifiGatewayHost: "192.168.1.1"
        )
        #expect(mixed == [
            .init(host: "192.168.1.42", port: 27777),
            .init(host: "10.0.0.7", port: 27778),
            .init(host: "192.168.1.50", port: 27777),
            .init(host: "192.168.1.1", port: 27777),
        ])

        // Public, loopback, CGNAT and port-0 reports are dropped; nothing at all when unpaired.
        let filtered = LanEndpointHelpers.buildCandidates(
            isPaired: true,
            bonjourEndpoints: [],
            reportedEndpoints: [
                .init(host: "8.8.8.8", port: 27777), .init(host: "127.0.0.1", port: 27777),
                .init(host: "100.64.0.1", port: 27777), .init(host: "10.20.30.175", port: 0),
            ],
            lastKnownHost: nil,
            wifiGatewayHost: nil
        )
        #expect(filtered.isEmpty)
        #expect(LanEndpointHelpers.buildCandidates(
            isPaired: false,
            bonjourEndpoints: [],
            reportedEndpoints: [.init(host: "10.20.30.175", port: 27777)],
            lastKnownHost: nil,
            wifiGatewayHost: nil
        ).isEmpty)
    }

    /// F-19 (scoped): off-subnet stale addresses are dropped, the hotspot gateway is kept.
    @Test func dialingKeepsTheGatewayAndDropsOffSubnetAddresses() {
        let candidates = LanEndpointHelpers.buildCandidates(
            isPaired: true,
            bonjourEndpoints: [.init(host: "192.168.43.20", port: 27777)],
            reportedEndpoints: [.init(host: "10.9.9.9", port: 27777)],
            lastKnownHost: "172.16.99.9",
            wifiGatewayHost: "192.168.43.1"
        )
        let subnets = [LanEndpointHelpers.LocalSubnet(name: "en0", ip: "192.168.43.198", netmask: "255.255.255.0")]
        #expect(LanEndpointHelpers.dialableCandidates(candidates, subnets: subnets) == [
            .init(host: "192.168.43.20", port: 27777),
            .init(host: "192.168.43.1", port: 27777),
        ])
    }

    @Test func phoneHotspotLinkIsTheMacsWifiGateway() {
        #expect(LanEndpointHelpers.isPhoneHotspotLink(routeHost: "10.20.30.175", wifiGateway: "10.20.30.175"))
        // Router network: the phone is a client, the gateway is the router.
        #expect(!LanEndpointHelpers.isPhoneHotspotLink(routeHost: "192.168.1.42", wifiGateway: "192.168.1.1"))
        #expect(!LanEndpointHelpers.isPhoneHotspotLink(routeHost: nil, wifiGateway: "10.20.30.175"))
        #expect(!LanEndpointHelpers.isPhoneHotspotLink(routeHost: "10.20.30.175", wifiGateway: nil))
        #expect(!LanEndpointHelpers.isPhoneHotspotLink(routeHost: "127.0.0.1", wifiGateway: "127.0.0.1"))
        #expect(!LanEndpointHelpers.isPhoneHotspotLink(routeHost: "8.8.8.8", wifiGateway: "8.8.8.8"))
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

    @Test func wifiEn0OutranksNatGatewayBridgeEvenWhenListedLast() {
        // Mac Internet Sharing creates bridge100 (192.168.2.1); QR pairing must still pick Wi-Fi.
        let ranked = LanEndpointHelpers.selectPreferredLocalInterfaces(
            interfaces: [("bridge100", "192.168.2.1"), ("en5", "10.0.0.7"), ("en0", "192.168.1.15")],
            wifiInterfaceNames: ["en0"]
        )
        #expect(ranked.first == .init(name: "en0", ip: "192.168.1.15"))
        #expect(ranked.map(\.ip) == ["192.168.1.15", "10.0.0.7", "192.168.2.1"])
        #expect(LanEndpointHelpers.selectPreferredLocalIPv4(
            interfaces: [("bridge100", "192.168.2.1"), ("en0", "192.168.1.15")]
        ).first == "192.168.1.15")
    }

    @Test func detectedWifiInterfaceBeatsEn0WhenEn0IsEthernet() {
        // Mac Studio / docked laptops: Wi-Fi can be en1 while en0 is wired.
        let ranked = LanEndpointHelpers.selectPreferredLocalInterfaces(
            interfaces: [("en0", "10.1.1.5"), ("en1", "192.168.1.20")],
            wifiInterfaceNames: ["en1"]
        )
        #expect(ranked.first == .init(name: "en1", ip: "192.168.1.20"))
        let badge = LanEndpointHelpers.interfaceBadge(for: ranked[0], wifiInterfaceNames: ["en1"])
        #expect(badge == "Wi-Fi (en1) · 192.168.1.20")
        #expect(LanEndpointHelpers.interfaceBadge(for: .init(name: "bridge100", ip: "192.168.2.1")) == "Bridge (bridge100) · 192.168.2.1")
    }

    @Test func rejectsPublicCgnatAndLinkLocalInterfaces() {
        let ranked = LanEndpointHelpers.selectPreferredLocalInterfaces(
            interfaces: [("en0", "8.8.8.8"), ("en1", "100.64.1.2"), ("en2", "169.254.3.4"), ("en3", "192.168.43.9")]
        )
        #expect(ranked == [.init(name: "en3", ip: "192.168.43.9")])
    }

    @Test func dropsCandidatesOutsideEveryConnectedSubnet() {
        let subnets: [LanEndpointHelpers.LocalSubnet] = [
            .init(name: "en0", ip: "10.20.30.198", netmask: "255.255.255.0"),
        ]
        let all: [LanEndpointHelpers.EndpointCandidate] = [
            .init(host: "10.20.30.175", port: 27777),   // gateway / phone on this network
            .init(host: "192.168.2.1", port: 27777),    // remembered from another network
            .init(host: "fe80::1", port: 27777),
        ]
        #expect(LanEndpointHelpers.dialableCandidates(all, subnets: subnets).map(\.host) == ["10.20.30.175", "fe80::1"])
        #expect(LanEndpointHelpers.dialableCandidates(all, subnets: []).map(\.host) == ["fe80::1"])
    }

    @Test func findsTheInterfaceThatReachesAHost() {
        let subnets: [LanEndpointHelpers.LocalSubnet] = [
            .init(name: "en0", ip: "10.20.30.198", netmask: "255.255.255.0"),
            .init(name: "utun4", ip: "10.40.50.125", netmask: "255.255.255.0"),
            .init(name: "lo0", ip: "127.0.0.1", netmask: "255.0.0.0"),
        ]
        #expect(LanEndpointHelpers.interfaceContaining(host: "10.20.30.175", in: subnets) == "en0")
        #expect(LanEndpointHelpers.interfaceContaining(host: "10.40.50.172", in: subnets) == "utun4")
        // A saved address from a network the Mac has left has no route at all.
        #expect(LanEndpointHelpers.interfaceContaining(host: "192.168.2.1", in: subnets) == nil)
        #expect(LanEndpointHelpers.interfaceContaining(host: "not-an-ip", in: subnets) == nil)
        #expect(LanEndpointHelpers.interfaceContaining(
            host: "10.1.2.3",
            in: [.init(name: "en5", ip: "10.0.0.2", netmask: "255.0.0.0"), .init(name: "en6", ip: "10.1.2.9", netmask: "255.255.255.0")]
        ) == "en6")
    }

    @Test func namesTheRouteMediumHonestly() {
        #expect(LanEndpointHelpers.routeMedium(interface: "en0", wifiInterfaceNames: ["en0"]) == .wifi)
        #expect(LanEndpointHelpers.routeMedium(interface: "utun4", wifiInterfaceNames: ["en0"]) == .usbTether)
        #expect(LanEndpointHelpers.routeMedium(interface: "en7", wifiInterfaceNames: ["en0"], tetherInterfaceNames: ["en7"]) == .usbTether)
        #expect(LanEndpointHelpers.routeMedium(interface: "en5", wifiInterfaceNames: ["en0"]) == .ethernet)
        #expect(LanEndpointHelpers.routeMedium(interface: nil, wifiInterfaceNames: ["en0"]).label == "LAN")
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
