import Testing
import Foundation
@testable import ConduitHelpers

/// The phone tethering a home router (Mac -> router [-> router] -> phone): finding the private hops
/// behind the Mac's router and adding them to the dial list after the on-subnet candidates.
struct LanUpstreamHelpersTests {
    private typealias EP = LanEndpointHelpers.EndpointCandidate

    @Test func upstreamHopMustBePrivateAndNotTheMacsGateway() {
        #expect(LanEndpointHelpers.usableUpstreamHop("10.95.222.90", defaultGateway: "192.168.0.1") == "10.95.222.90")
        #expect(LanEndpointHelpers.usableUpstreamHop(" 172.20.1.1 ", defaultGateway: nil) == "172.20.1.1")
        // On the phone's own hotspot hop 1 is the phone; a hop equal to the gateway is never used.
        #expect(LanEndpointHelpers.usableUpstreamHop("192.168.0.1", defaultGateway: "192.168.0.1") == nil)
        for bad in ["198.51.100.7", "100.64.0.1", "169.254.1.1", "fd7a::1", "", "router.lan"] {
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

    @Test func probesTwoToFourHopsDeep() {
        #expect(LanEndpointHelpers.upstreamProbeTTLs == 2...4)
    }

    @Test func sequenceNamesTheHopThatAnswered() {
        let echo = LanEndpointHelpers.icmpEchoRequest(identifier: 0xBEEF, sequence: 3)
        #expect(LanEndpointHelpers.timeExceededSequence(timeExceeded(quoting: echo), identifier: 0xBEEF) == 3)
        #expect(LanEndpointHelpers.timeExceededSequence(timeExceeded(quoting: echo), identifier: 0xBEEE) == nil)
        #expect(LanEndpointHelpers.timeExceededSequence(timeExceeded(quoting: echo, type: 3), identifier: 0xBEEF) == nil)
    }

    @Test func oneRouterLayoutKeepsThePhoneAndStopsAtTheCarrier() {
        // Mac -> router (gateway, not probed) -> phone (TTL 2) -> carrier's public hop (TTL 3).
        let hops = LanEndpointHelpers.usableUpstreamHops(
            [2: "10.95.222.90", 3: "198.51.100.7", 4: "10.200.0.1"], defaultGateway: "192.168.0.1"
        )
        #expect(hops == ["10.95.222.90"])
    }

    @Test func twoRouterLayoutListsBothHopsNearestFirst() {
        // Mac -> extender (gateway) -> home router (TTL 2) -> phone (TTL 3); TTL 4 went unanswered.
        let hops = LanEndpointHelpers.usableUpstreamHops(
            [3: "10.9.8.20", 2: "192.168.0.1"], defaultGateway: "10.7.0.1"
        )
        #expect(hops == ["192.168.0.1", "10.9.8.20"])
    }

    @Test func hopsSkipGapsTheGatewayAndRepeats() {
        #expect(LanEndpointHelpers.usableUpstreamHops([:], defaultGateway: "10.7.0.1") == [])
        // A silent TTL 2 does not hide the phone at TTL 3.
        #expect(LanEndpointHelpers.usableUpstreamHops([3: "10.9.8.20"], defaultGateway: nil) == ["10.9.8.20"])
        // A loop answering twice with the same router, or with the gateway itself, adds nothing.
        #expect(LanEndpointHelpers.usableUpstreamHops(
            [2: "10.7.0.1", 3: "192.168.0.1", 4: "192.168.0.1"], defaultGateway: "10.7.0.1"
        ) == ["192.168.0.1"])
        // CGNAT and link-local answers are the far side too: the walk stops there.
        #expect(LanEndpointHelpers.usableUpstreamHops([2: "100.64.0.1", 3: "10.1.1.1"], defaultGateway: nil) == [])
        #expect(LanEndpointHelpers.usableUpstreamHops([2: "169.254.1.1", 3: "10.1.1.1"], defaultGateway: nil) == [])
    }

    @Test func upstreamHopsAreDialedAfterTheOnSubnetCandidatesNearestFirst() {
        let subnets: [LanEndpointHelpers.LocalSubnet] = [.init(name: "en0", ip: "192.168.0.81", netmask: "255.255.255.0")]
        // The router is the Mac's Wi-Fi gateway; the last tether address is off-subnet and dropped
        // (F-19). The hops found behind the router go after the on-subnet entries, in order.
        let dialable = LanEndpointHelpers.dialableCandidates(
            [EP(host: "10.19.52.32", port: 27777), EP(host: "192.168.0.1", port: 27777)],
            subnets: subnets
        )
        #expect(LanEndpointHelpers.appendingUpstreamHops(dialable, hops: ["10.95.222.90"]) == [
            EP(host: "192.168.0.1", port: 27777),
            EP(host: "10.95.222.90", port: 27777),
        ])
        #expect(LanEndpointHelpers.appendingUpstreamHops([], hops: ["172.20.0.1", "10.95.222.90"]) == [
            EP(host: "172.20.0.1", port: 27777),
            EP(host: "10.95.222.90", port: 27777),
        ])
    }

    @Test func bleEndpointsAreAddedOffSubnetButOnlyPrivate() {
        let onSubnet = [EP(host: "192.168.0.20", port: 27777)]
        // The phone's own sealed addresses: kept even off this Mac's subnet, never duplicated.
        #expect(LanEndpointHelpers.appendingBleEndpoints(onSubnet, ble: [
            EP(host: "10.95.222.90", port: 27777), EP(host: "192.168.0.20", port: 27777),
        ]) == [EP(host: "192.168.0.20", port: 27777), EP(host: "10.95.222.90", port: 27777)])
        // Public, CGNAT, IPv6 and port 0 are not dialled from Bluetooth answers.
        #expect(LanEndpointHelpers.appendingBleEndpoints([], ble: [
            EP(host: "8.8.8.8", port: 27777), EP(host: "100.64.1.2", port: 27777),
            EP(host: "fd00::1", port: 27777), EP(host: "10.0.0.2", port: 0),
        ]) == [])
    }

    @Test func upstreamHopsAreNeitherDuplicatedNorAddedWhenUnusable() {
        let list = [EP(host: "10.95.222.90", port: 27777)]
        #expect(LanEndpointHelpers.appendingUpstreamHops(list, hops: ["10.95.222.90"]) == list)
        #expect(LanEndpointHelpers.appendingUpstreamHops(list, hops: []) == list)
        #expect(LanEndpointHelpers.appendingUpstreamHops(list, hops: ["8.8.8.8", "fd7a::1"]) == list)
        #expect(LanEndpointHelpers.appendingUpstreamHops([], hops: ["10.95.222.90"], port: 0) == [])
        #expect(LanEndpointHelpers.appendingUpstreamHops([], hops: ["10.95.222.90", "10.95.222.90"]) == list)
    }

    @Test func trackerCapsSweepsAndDialsAtThePhonesDepth() {
        var t = UpstreamHopTracker()
        #expect(t.nextProbeTTLs == 2...4)
        // Phone at TTL 2; the carrier answers privately at TTL 3 and 4.
        let changed1 = t.recordSweep([2: "10.95.222.90", 3: "10.200.0.1", 4: "10.200.0.2"], gateway: "192.168.0.1")
        #expect(changed1)
        #expect(t.dialHops == ["10.95.222.90", "10.200.0.1", "10.200.0.2"])
        let changed2 = t.phoneConnected(at: "10.95.222.90")
        #expect(changed2)
        #expect(t.phoneDepth == 2)
        #expect(t.dialHops == ["10.95.222.90"])
        #expect(t.nextProbeTTLs == 2...2)
        // Connecting through something else (or again) changes nothing.
        let changed3 = t.phoneConnected(at: "192.168.0.50")
        #expect(!changed3)
        #expect(t.phoneDepth == 2)
    }

    @Test func trackerKeepsAHopWhoseAnswerWasLost() {
        var t = UpstreamHopTracker()
        t.recordSweep([2: "192.168.0.1", 3: "10.9.8.20"], gateway: "10.7.0.1")
        // The phone's Time Exceeded got lost this time; the router's arrived.
        let changed4 = t.recordSweep([2: "192.168.0.1"], gateway: "10.7.0.1")
        #expect(!changed4)
        #expect(t.dialHops == ["192.168.0.1", "10.9.8.20"])
        // The phone tethered again: the same TTL answers with a new address.
        let changed5 = t.recordSweep([3: "10.9.9.33"], gateway: "10.7.0.1")
        #expect(changed5)
        #expect(t.dialHops == ["192.168.0.1", "10.9.9.33"])
        // Nothing at all came back: everything is kept.
        let changed6 = t.recordSweep([:], gateway: "10.7.0.1")
        #expect(!changed6)
        #expect(t.dialHops == ["192.168.0.1", "10.9.9.33"])
    }

    @Test func trackerForgetsEverythingBehindAnotherGateway() {
        var t = UpstreamHopTracker()
        t.recordSweep([2: "10.95.222.90"], gateway: "192.168.0.1")
        t.phoneConnected(at: "10.95.222.90")
        let changed7 = t.recordSweep([2: "192.168.1.1", 3: "10.9.8.20"], gateway: "10.7.0.1")
        #expect(changed7)
        #expect(t.phoneDepth == nil)
        #expect(t.dialHops == ["192.168.1.1", "10.9.8.20"])
        t.reset()
        #expect(t.gateway == nil && t.dialHops.isEmpty && t.nextProbeTTLs == 2...4)
    }

    @Test func trackerKeepsTheCapWhileThePhoneKeepsAnswering() {
        var t = UpstreamHopTracker()
        t.recordSweep([2: "10.95.222.90", 3: "10.200.0.1"], gateway: "192.168.0.1")
        t.phoneConnected(at: "10.95.222.90")
        // Answers past the cap are forgotten and never come back, however long the app is down.
        #expect(t.answers == [2: "10.95.222.90"])
        for _ in 0..<50 { t.recordSweep([2: "10.95.222.90", 3: "10.200.0.1"], gateway: "192.168.0.1") }
        #expect(t.phoneDepth == 2 && t.dialHops == ["10.95.222.90"])
    }

    @Test func trackerLiftsTheCapWhenTheCappedHopChanges() {
        var t = UpstreamHopTracker()
        t.recordSweep([2: "10.95.222.90"], gateway: "192.168.0.1")
        t.phoneConnected(at: "10.95.222.90")
        // Another router now answers at that depth: look deeper again, from this sweep on.
        let changed = t.recordSweep([2: "192.168.8.1"], gateway: "192.168.0.1")
        #expect(changed)
        #expect(t.phoneDepth == nil && t.nextProbeTTLs == 2...4)
        #expect(t.dialHops == ["192.168.8.1"])
    }

    @Test func trackerLiftsTheCapAfterTheCappedHopStaysSilent() {
        var t = UpstreamHopTracker()
        t.recordSweep([2: "10.95.222.90"], gateway: "192.168.0.1")
        t.phoneConnected(at: "10.95.222.90")
        for _ in 0..<(UpstreamHopTracker.silentSweepsBeforeUncapping - 1) {
            t.recordSweep([:], gateway: "192.168.0.1")
        }
        #expect(t.phoneDepth == 2)
        // One answer in between resets the count.
        t.recordSweep([2: "10.95.222.90"], gateway: "192.168.0.1")
        for _ in 0..<(UpstreamHopTracker.silentSweepsBeforeUncapping - 1) {
            t.recordSweep([:], gateway: "192.168.0.1")
        }
        #expect(t.phoneDepth == 2)
        t.recordSweep([:], gateway: "192.168.0.1")
        #expect(t.phoneDepth == nil && t.nextProbeTTLs == 2...4)
        // The last known address stays dialable meanwhile.
        #expect(t.dialHops == ["10.95.222.90"])
    }

    @Test func settingKeepsItsStoredName() {
        #expect(DefaultsKey.findPhoneBehindRouter.rawValue == "conduit.lan.findPhoneBehindRouter")
    }
}
