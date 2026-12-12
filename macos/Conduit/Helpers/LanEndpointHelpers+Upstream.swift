import Foundation

/// Reaching the phone when it is the *upstream* of this Mac's router: the phone Ethernet- (or
/// USB-) tethers a home router and the Mac sits behind that router.
///
/// In that layout the phone is the second hop from the Mac, its tether address changes every
/// tethering session, Bonjour cannot cross the router's NAT, and the Mac's own gateway is the
/// router, not the phone. A TTL-2 ICMP probe toward a documentation-only address finds the phone
/// without any outside traffic. The address is found fresh on the network the Mac is on now, so
/// it is not the remembered off-subnet address that F-19 stops dialing.
extension LanEndpointHelpers {
    /// TEST-NET-1 (RFC 5737): never routed on the internet. A TTL-2 echo toward it expires at the
    /// second hop, so the probe reaches nobody but this Mac's router and the hop behind it.
    public static let upstreamProbeTarget = "192.0.2.1"

    /// Hop limit for the probe: hop 1 is this Mac's router, hop 2 is the phone that tethers it.
    public static let upstreamProbeTTL: Int32 = 2

    /// The second hop is only worth dialing when it is RFC 1918 and is not this Mac's own gateway.
    public static func usableUpstreamHop(_ hop: String?, defaultGateway: String?) -> String? {
        guard let clean = hop?.trimmingCharacters(in: .whitespacesAndNewlines),
              isPrivateRfc1918IPv4(clean)
        else {
            return nil
        }
        if let gw = defaultGateway?.trimmingCharacters(in: .whitespacesAndNewlines), gw == clean {
            return nil
        }
        return clean
    }

    /// RFC 1071 Internet checksum.
    public static func internetChecksum(_ bytes: [UInt8]) -> UInt16 {
        var sum: UInt32 = 0
        var i = 0
        while i + 1 < bytes.count {
            sum &+= UInt32(bytes[i]) << 8 | UInt32(bytes[i + 1])
            i += 2
        }
        if i < bytes.count {
            sum &+= UInt32(bytes[i]) << 8
        }
        while sum >> 16 != 0 {
            sum = (sum & 0xFFFF) &+ (sum >> 16)
        }
        return ~UInt16(truncatingIfNeeded: sum)
    }

    /// An ICMP echo request (type 8, code 0) with a valid checksum.
    public static func icmpEchoRequest(identifier: UInt16, sequence: UInt16, payloadSize: Int = 8) -> [UInt8] {
        var packet: [UInt8] = [
            8, 0, 0, 0,
            UInt8(identifier >> 8), UInt8(identifier & 0xFF),
            UInt8(sequence >> 8), UInt8(sequence & 0xFF),
        ]
        packet.append(contentsOf: [UInt8](repeating: 0x43, count: max(0, payloadSize)))
        let sum = internetChecksum(packet)
        packet[2] = UInt8(sum >> 8)
        packet[3] = UInt8(sum & 0xFF)
        return packet
    }

    /// `true` iff `packet` (as read from a macOS ICMP datagram socket, with or without the leading
    /// IPv4 header) is an ICMP Time Exceeded (type 11) that quotes our echo request. RFC 792 only
    /// promises the first 8 bytes of the original datagram, which hold the identifier and sequence.
    public static func isTimeExceededReply(_ packet: [UInt8], identifier: UInt16, sequence: UInt16) -> Bool {
        var icmp = packet[...]
        if let first = packet.first, first >> 4 == 4 {
            let ihl = Int(first & 0x0F) * 4
            guard ihl >= 20, packet.count > ihl else { return false }
            icmp = packet[ihl...]
        }
        let base = icmp.startIndex
        // ICMP header (8) + quoted IPv4 header (>= 20) + quoted ICMP header (8).
        guard icmp.count >= 8 + 20 + 8, icmp[base] == 11 else { return false }
        let inner = base + 8
        guard icmp[inner] >> 4 == 4 else { return false }
        let innerIhl = Int(icmp[inner] & 0x0F) * 4
        guard innerIhl >= 20, icmp[inner + 9] == 1 else { return false } // quoted protocol: ICMP
        let quoted = inner + innerIhl
        guard quoted + 8 <= icmp.endIndex, icmp[quoted] == 8 else { return false } // echo request
        let id = UInt16(icmp[quoted + 4]) << 8 | UInt16(icmp[quoted + 5])
        let seq = UInt16(icmp[quoted + 6]) << 8 | UInt16(icmp[quoted + 7])
        return id == identifier && seq == sequence
    }

    /// The dial list with the phone found behind the router appended after the on-subnet
    /// candidates (the transport staggers dials 250 ms apart in this order). Only an RFC 1918
    /// address that is not already listed is added.
    public static func appendingUpstreamHop(
        _ dialable: [EndpointCandidate],
        hop: String?,
        port: UInt16 = 27777
    ) -> [EndpointCandidate] {
        guard let hop, port > 0, isPrivateRfc1918IPv4(hop) else { return dialable }
        let candidate = EndpointCandidate(host: hop, port: port)
        guard !dialable.contains(candidate) else { return dialable }
        return dialable + [candidate]
    }
}
