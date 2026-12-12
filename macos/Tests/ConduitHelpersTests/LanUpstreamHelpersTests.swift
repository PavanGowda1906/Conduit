import Testing
import Foundation
@testable import ConduitHelpers

/// The phone tethering a home router (Mac -> router -> phone): finding it one hop past the router
/// and adding it to the dial list after the on-subnet candidates.
struct LanUpstreamHelpersTests {
    private typealias EP = LanEndpointHelpers.EndpointCandidate

    @Test func upstreamHopMustBePrivateAndNotTheMacsGateway() {
        #expect(LanEndpointHelpers.usableUpstreamHop("10.95.222.90", defaultGateway: "192.168.0.1") == "10.95.222.90")
        #expect(LanEndpointHelpers.usableUpstreamHop(" 172.20.1.1 ", defaultGateway: nil) == "172.20.1.1")
        // On the phone's own hotspot hop 1 is the phone; a hop equal to the gateway is never used.
        #expect(LanEndpointHelpers.usableUpstreamHop("192.168.0.1", defaultGateway: "192.168.0.1") == nil)
        for bad in ["152.57.132.190", "100.64.0.1", "169.254.1.1", "fd7a::1", "", "router.lan"] {
            #expect(LanEndpointHelpers.usableUpstreamHop(bad, defaultGateway: "192.168.0.1") == nil)
        }
        #expect(LanEndpointHelpers.usableUpstreamHop(nil, defaultGateway: "192.168.0.1") == nil)
    }

    @Test func echoRequestHasAValidChecksum() {
        let packet = LanEndpointHelpers.icmpEchoRequest(identifier: 0x1234, sequence: 1)
        #expect(packet.count == 16)
        #expect(packet[0] == 8 && packet[1] == 0)
        #expect(packet[4] == 0x12 && packet[5] == 0x34 && packet[6] == 0 && packet[7] == 1)
        // Summing a packet that carries its own correct checksum yields zero.
        #expect(LanEndpointHelpers.internetChecksum(packet) == 0)
        // Odd length is padded, not dropped.
        #expect(LanEndpointHelpers.internetChecksum([0xFF]) == 0x00FF)
    }

    /// A Time Exceeded as the phone sends it: [outer IPv4] + ICMP 11 + quoted IPv4 + quoted echo.
    private func timeExceeded(
        quoting echo: [UInt8],
        type: UInt8 = 11,
        innerProtocol: UInt8 = 1,
        withOuterHeader: Bool = true
    ) -> [UInt8] {
        var innerIp = [UInt8](repeating: 0, count: 20)
        innerIp[0] = 0x45
        innerIp[8] = 1 // TTL left when it expired
        innerIp[9] = innerProtocol
        let icmp: [UInt8] = [type, 0, 0, 0, 0, 0, 0, 0] + innerIp + echo
        guard withOuterHeader else { return icmp }
        var outer = [UInt8](repeating: 0, count: 20)
        outer[0] = 0x45
        outer[9] = 1
        return outer + icmp
    }

    @Test func recognisesOnlyTheTimeExceededThatQuotesOurEcho() {
        let echo = LanEndpointHelpers.icmpEchoRequest(identifier: 0xBEEF, sequence: 1)
        #expect(LanEndpointHelpers.isTimeExceededReply(timeExceeded(quoting: echo), identifier: 0xBEEF, sequence: 1))
        #expect(LanEndpointHelpers.isTimeExceededReply(
            timeExceeded(quoting: echo, withOuterHeader: false), identifier: 0xBEEF, sequence: 1
        ))
        // Someone else's probe, another sequence, an echo reply, a quoted UDP datagram.
        #expect(!LanEndpointHelpers.isTimeExceededReply(timeExceeded(quoting: echo), identifier: 0xBEEE, sequence: 1))
        #expect(!LanEndpointHelpers.isTimeExceededReply(timeExceeded(quoting: echo), identifier: 0xBEEF, sequence: 2))
        #expect(!LanEndpointHelpers.isTimeExceededReply(timeExceeded(quoting: echo, type: 0), identifier: 0xBEEF, sequence: 1))
        #expect(!LanEndpointHelpers.isTimeExceededReply(
            timeExceeded(quoting: echo, innerProtocol: 17), identifier: 0xBEEF, sequence: 1
        ))
        // RFC 792 only promises the first 8 bytes of the original datagram: that is enough.
        #expect(LanEndpointHelpers.isTimeExceededReply(
            timeExceeded(quoting: Array(echo.prefix(8))), identifier: 0xBEEF, sequence: 1
        ))
        // Cut into the quoted echo header itself: not enough to tell whose probe it was.
        #expect(!LanEndpointHelpers.isTimeExceededReply(
            timeExceeded(quoting: Array(echo.prefix(5))), identifier: 0xBEEF, sequence: 1
        ))
        #expect(!LanEndpointHelpers.isTimeExceededReply([], identifier: 0xBEEF, sequence: 1))
    }

    @Test func upstreamHopIsDialedAfterTheOnSubnetCandidates() {
        let subnets: [LanEndpointHelpers.LocalSubnet] = [.init(name: "en0", ip: "192.168.0.81", netmask: "255.255.255.0")]
        // The router is the Mac's Wi-Fi gateway; the last tether address is off-subnet and dropped
        // (F-19). The phone found one hop past the router goes after the on-subnet entries.
        let dialable = LanEndpointHelpers.dialableCandidates(
            [EP(host: "10.19.52.32", port: 27777), EP(host: "192.168.0.1", port: 27777)],
            subnets: subnets
        )
        #expect(LanEndpointHelpers.appendingUpstreamHop(dialable, hop: "10.95.222.90") == [
            EP(host: "192.168.0.1", port: 27777),
            EP(host: "10.95.222.90", port: 27777),
        ])
    }

    @Test func upstreamHopIsNeitherDuplicatedNorAddedWhenUnusable() {
        let list = [EP(host: "10.95.222.90", port: 27777)]
        #expect(LanEndpointHelpers.appendingUpstreamHop(list, hop: "10.95.222.90") == list)
        #expect(LanEndpointHelpers.appendingUpstreamHop(list, hop: nil) == list)
        #expect(LanEndpointHelpers.appendingUpstreamHop(list, hop: "8.8.8.8") == list)
        #expect(LanEndpointHelpers.appendingUpstreamHop(list, hop: "fd7a::1") == list)
        #expect(LanEndpointHelpers.appendingUpstreamHop([], hop: "10.95.222.90", port: 0) == [])
    }

    @Test func settingKeepsItsStoredName() {
        #expect(DefaultsKey.findPhoneBehindRouter.rawValue == "conduit.lan.findPhoneBehindRouter")
    }
}
