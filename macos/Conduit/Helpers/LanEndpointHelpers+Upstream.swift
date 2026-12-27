import Foundation

/// Reaching the phone when it is the *upstream* of this Mac's router(s): the phone Ethernet- (or
/// USB-) tethers a home router and the Mac sits behind that router, possibly behind a second
/// router or extender as well.
///
/// In that layout the phone is two or more hops from the Mac, its tether address changes every
/// tethering session, Bonjour cannot cross the routers' NAT, and the Mac's own gateway is a
/// router, not the phone. ICMP probes with TTL 2, 3 and 4 toward a documentation-only address
/// find every private hop up to three routers deep without any outside traffic. The addresses are
/// found fresh on the network the Mac is on now, so they are not the remembered off-subnet
/// addresses that F-19 stops dialing. The transport keeps the first hop that accepts a TCP
/// connection on the Conduit port (routers in front of the phone refuse it); the v3 handshake
/// then proves it is the paired phone.
extension LanEndpointHelpers {
    /// TEST-NET-1 (RFC 5737): never routed on the internet. An echo toward it expires at the hop
    /// its TTL names, so the probes reach nobody but the hops between this Mac and the internet.
    public static let upstreamProbeTarget = "192.0.2.1"

    /// Hop limits for the probes. Hop 1 is this Mac's router; the phone is hop 2 behind one router
    /// (2026-12-12) and hop 3 behind a router plus an extender (2026-12-13).
    public static let upstreamProbeTTLs: ClosedRange<Int32> = 2...4

    /// A hop is only worth dialing when it is RFC 1918 and is not this Mac's own gateway.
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

    /// The hops worth dialing, nearest first, from the probe answers keyed by TTL. A TTL that got
    /// no answer is skipped. The walk stops at the first answer that is not RFC 1918 (a public or
    /// CGNAT address is the internet side: nothing past it is in this home), and never goes past
    /// `maxTTL` (the depth the phone was found at). The Mac's own gateway and repeats are left out.
    public static func usableUpstreamHops(
        _ answers: [Int32: String],
        defaultGateway: String?,
        maxTTL: Int32? = nil
    ) -> [String] {
        var hops: [String] = []
        for ttl in answers.keys.sorted() where maxTTL.map({ ttl <= $0 }) ?? true {
            guard let raw = answers[ttl] else { continue }
            let clean = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            guard isPrivateRfc1918IPv4(clean) else { break }
            guard let usable = usableUpstreamHop(clean, defaultGateway: defaultGateway),
                  !hops.contains(usable)
            else {
                continue
            }
            hops.append(usable)
        }
        return hops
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
    /// IPv4 header) is an ICMP Time Exceeded (type 11) that quotes our echo request.
    public static func isTimeExceededReply(_ packet: [UInt8], identifier: UInt16, sequence: UInt16) -> Bool {
        timeExceededSequence(packet, identifier: identifier) == sequence
    }

    /// The sequence number of our echo request quoted by an ICMP Time Exceeded (type 11), or nil
    /// when `packet` is anything else. RFC 792 only promises the first 8 bytes of the original
    /// datagram, which hold the identifier and sequence.
    public static func timeExceededSequence(_ packet: [UInt8], identifier: UInt16) -> UInt16? {
        var icmp = packet[...]
        if let first = packet.first, first >> 4 == 4 {
            let ihl = Int(first & 0x0F) * 4
            guard ihl >= 20, packet.count > ihl else { return nil }
            icmp = packet[ihl...]
        }
        let base = icmp.startIndex
        // ICMP header (8) + quoted IPv4 header (>= 20) + quoted ICMP header (8).
        guard icmp.count >= 8 + 20 + 8, icmp[base] == 11 else { return nil }
        let inner = base + 8
        guard icmp[inner] >> 4 == 4 else { return nil }
        let innerIhl = Int(icmp[inner] & 0x0F) * 4
        guard innerIhl >= 20, icmp[inner + 9] == 1 else { return nil } // quoted protocol: ICMP
        let quoted = inner + innerIhl
        guard quoted + 8 <= icmp.endIndex, icmp[quoted] == 8 else { return nil } // echo request
        let id = UInt16(icmp[quoted + 4]) << 8 | UInt16(icmp[quoted + 5])
        guard id == identifier else { return nil }
        return UInt16(icmp[quoted + 6]) << 8 | UInt16(icmp[quoted + 7])
    }

    /// The hops the phone in use may be at. The way out behind the router can be another paired phone
    /// that shares its internet: it would count this phone's key as a wrong one and lock this Mac out
    /// after a few. So with several phones only the one known to be there (it was reached there, or
    /// its own addresses say so) is looked for there.
    public static func hopsForPhone(_ hops: [String], peerId: String, ownHosts: [String],
                                    phoneBehindRouter: String?, otherPhones: Bool) -> [String] {
        if !otherPhones || phoneBehindRouter == peerId { return hops }
        return hops.filter(ownHosts.contains)
    }

    /// The dial list with the hops found behind the router(s) appended, nearest first, after the
    /// on-subnet candidates. The transport starts one dial every 250 ms in this order and stops at
    /// the first that connects, so a router in front of the phone refuses at once and a farther
    /// hop is only dialed if nothing has connected by its turn. Only RFC 1918 addresses that are
    /// not already listed are added.
    public static func appendingUpstreamHops(
        _ dialable: [EndpointCandidate],
        hops: [String],
        port: UInt16 = 27777
    ) -> [EndpointCandidate] {
        guard port > 0 else { return dialable }
        var list = dialable
        for hop in hops where isPrivateRfc1918IPv4(hop) {
            let candidate = EndpointCandidate(host: hop, port: port)
            if !list.contains(candidate) { list.append(candidate) }
        }
        return list
    }
}

extension LanEndpointHelpers {
    /// Adds the addresses the paired phone sent over Bluetooth (sealed, so they are its own, not
    /// a stranger's). Like the hops behind a router, they may sit on another subnet (Office
    /// Kit's "cross-segment" case), so they are not limited to this Mac's subnets; they are
    /// limited to private IPv4 so nothing is dialled across the internet. v3 auth still decides.
    public static func appendingBleEndpoints(
        _ dialable: [EndpointCandidate],
        ble: [EndpointCandidate]
    ) -> [EndpointCandidate] {
        var list = dialable
        for ep in ble where ep.port > 0 && isPrivateRfc1918IPv4(ep.host) {
            if !list.contains(ep) { list.append(ep) }
        }
        return list
    }
}

/// What the "phone behind a router" sweeps have learned on the network the Mac is on now.
///
/// - Answers are kept per TTL behind one gateway: a TTL that answers again takes the new address,
///   a TTL that stays silent keeps its last one, so a single lost Time Exceeded never drops the
///   phone from the dial list.
/// - Once the tunnel connects to one of the hops, that hop's TTL caps every later sweep and dial,
///   and answers past it are forgotten: nothing past the phone (the carrier's equipment) is
///   probed or dialed again while the phone keeps answering there.
/// - The cap is lifted only by the capped hop itself: when it answers with another address (a new
///   tethering session, or another device now sits at that depth) or stays silent for
///   `silentSweepsBeforeUncapping` sweeps in a row (about 2 min at one sweep per 15 s).
/// - Another gateway means another network: everything is forgotten.
public struct UpstreamHopTracker: Equatable, Sendable {
    public static let silentSweepsBeforeUncapping = 8

    public private(set) var gateway: String?
    public private(set) var answers: [Int32: String] = [:]
    /// The TTL the phone answered at, once a session connected to it behind `gateway`.
    public private(set) var phoneDepth: Int32?
    private var silentAtDepth = 0

    public init() {}

    /// The TTLs the next sweep probes.
    public var nextProbeTTLs: ClosedRange<Int32> {
        let all = LanEndpointHelpers.upstreamProbeTTLs
        guard let depth = phoneDepth, all.contains(depth) else { return all }
        return all.lowerBound...depth
    }

    /// The hops to dial, nearest first.
    public var dialHops: [String] {
        LanEndpointHelpers.usableUpstreamHops(answers, defaultGateway: gateway, maxTTL: phoneDepth)
    }

    /// Records one sweep's answers, found behind `gateway`. Returns whether `dialHops` changed.
    @discardableResult
    public mutating func recordSweep(_ fresh: [Int32: String], gateway: String?) -> Bool {
        let before = dialHops
        if gateway != self.gateway {
            reset()
            self.gateway = gateway
        }
        if let depth = phoneDepth {
            let previous = answers[depth]
            switch fresh[depth] {
            case nil:
                silentAtDepth += 1
                if silentAtDepth >= Self.silentSweepsBeforeUncapping { uncap() }
            case let now? where now != previous:
                uncap()
            default:
                silentAtDepth = 0
            }
        }
        let kept = phoneDepth.map { cap in fresh.filter { $0.key <= cap } } ?? fresh
        answers.merge(kept) { _, new in new }
        return dialHops != before
    }

    /// A session (past the v3 handshake) runs over the LAN to `host`. When it is one of the hops,
    /// its TTL becomes the cap. Returns whether `dialHops` changed.
    @discardableResult
    public mutating func phoneConnected(at host: String) -> Bool {
        let before = dialHops
        let clean = host.trimmingCharacters(in: .whitespacesAndNewlines)
        if let depth = answers.filter({ $0.value == clean }).keys.min() {
            phoneDepth = depth
            silentAtDepth = 0
            answers = answers.filter { $0.key <= depth }
        }
        return dialHops != before
    }

    /// Forgets everything (another network, or the setting turned off).
    public mutating func reset() {
        gateway = nil
        answers = [:]
        uncap()
    }

    private mutating func uncap() {
        phoneDepth = nil
        silentAtDepth = 0
    }
}
