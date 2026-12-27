import Foundation
import Darwin

/// Pure validation, DNS-SD TXT parsing, interface selection, and candidate ordering helpers for
/// Conduit peer-to-peer encrypted LAN discovery. Shared between app and `ConduitHelpersTests`.
public enum LanEndpointHelpers {
    public struct EndpointCandidate: Equatable, Hashable, Sendable {
        public let host: String
        public let port: UInt16

        public init(host: String, port: UInt16) {
            self.host = host
            self.port = port
        }
    }

    /// Returns `true` iff `host` is a valid IP literal inside RFC 1918 private IPv4
    /// (`10/8`, `172.16/12`, `192.168/16`), IPv4 link-local (`169.254/16`), IPv6 ULA (`fc00::/7`),
    /// IPv6 link-local (`fe80::/10`), or (only if `allowLoopback` is true) loopback.
    public static func isAllowedPeerHost(_ rawHost: String, allowLoopback: Bool = false) -> Bool {
        let host = rawHost.trimmingCharacters(in: .whitespacesAndNewlines)
            .split(separator: "%", maxSplits: 1)
            .first
            .map(String.init) ?? ""
        guard !host.isEmpty else { return false }

        var v4 = in_addr()
        if inet_pton(AF_INET, host, &v4) == 1 {
            return isAllowedIPv4(ntohl(v4.s_addr), allowLoopback: allowLoopback)
        }

        var v6 = in6_addr()
        if inet_pton(AF_INET6, host, &v6) == 1 {
            return isAllowedIPv6(v6, allowLoopback: allowLoopback)
        }

        return false
    }

    /// Returns `true` strictly for RFC 1918 private IPv4 (`10/8`, `172.16/12`, `192.168/16`).
    public static func isPrivateRfc1918IPv4(_ rawHost: String) -> Bool {
        var v4 = in_addr()
        guard inet_pton(AF_INET, rawHost.trimmingCharacters(in: .whitespacesAndNewlines), &v4) == 1 else {
            return false
        }
        let ip = ntohl(v4.s_addr)
        let b0 = (ip >> 24) & 0xFF
        let b1 = (ip >> 16) & 0xFF
        return b0 == 10 || (b0 == 172 && (16...31).contains(b1)) || (b0 == 192 && b1 == 168)
    }

    /// Parses raw DNS-SD TXT record bytes (`[length-byte][key=value]`) cleanly without throwing.
    public static func parseTxtRecord(_ data: Data) -> [String: String] {
        var out: [String: String] = [:]
        var idx = data.startIndex
        while idx < data.endIndex {
            let len = Int(data[idx])
            idx = data.index(after: idx)
            if len == 0 { continue }
            guard let end = data.index(idx, offsetBy: len, limitedBy: data.endIndex) else {
                break
            }
            if let entry = String(data: data[idx..<end], encoding: .utf8), !entry.isEmpty {
                if let eq = entry.firstIndex(of: "=") {
                    let key = String(entry[..<eq])
                    let val = String(entry[entry.index(after: eq)...])
                    if !key.isEmpty && out[key] == nil {
                        out[key] = val
                    }
                } else if out[entry] == nil {
                    out[entry] = ""
                }
            }
            idx = end
        }
        return out
    }

    /// Matches `_conduit._tcp` TXT records strictly to `v == "3"` and `id == pairedPeerId`.
    /// The paired phone's `_conduit._tcp` record: `v=3` and either the rotating tag `t=` that only
    /// this pairing recognises (`tagMatches`, anywhere-link plan 1.4) or, from an older phone, the
    /// stable `id=<peer id>`.
    public static func matchesPairedTxtRecord(
        _ txt: [String: String],
        pairedPeerId: String,
        tagMatches: (String) -> Bool = { _ in false }
    ) -> Bool {
        guard !pairedPeerId.isEmpty, txt["v"] == "3" else { return false }
        if txt["id"] == pairedPeerId { return true }
        if let tag = txt["t"], tag.count == 16 { return tagMatches(tag) }
        return false
    }

    /// The phone a `_conduit._tcp` record belongs to, as far as this Mac can tell. It says who is nearby and
    /// nothing else: a phone that is not in use is never dialled for it.
    public static func announcedPeer(_ txt: [String: String], ownerOfTag: (String) -> String?) -> String? {
        guard txt["v"] == "3" else { return nil }
        if let tag = txt["t"], tag.count == 16, let owner = ownerOfTag(tag) { return owner }
        return txt["id"].flatMap { $0.isEmpty ? nil : $0 }
    }

    /// The data of the DNS PTR record that announces service `name` of `type` in `domain`: its full name as
    /// length-prefixed labels. Nil when a part does not fit.
    public static func ptrRecordData(name: String, type: String, domain: String) -> [UInt8]? {
        let labels = [name] + (type.split(separator: ".") + domain.split(separator: ".")).map(String.init)
        var out: [UInt8] = []
        for label in labels {
            let bytes = Array(label.utf8)
            guard (1...63).contains(bytes.count) else { return nil }
            out.append(UInt8(bytes.count))
            out += bytes
        }
        out.append(0)
        return out.count <= 255 ? out : nil
    }

    /// Builds prioritized, deduplicated, allowlist-validated candidate LAN endpoints:
    /// 1. Verified Bonjour/mDNS resolved endpoints (IPv4 preferred before IPv6)
    /// 2. Persisted `lastKnownHost`
    /// 3. Current Wi-Fi default gateway IPv4 whenever paired (the hotspot case).
    /// Bonjour answers, then the addresses the phone reported over the authenticated session
    /// (`sys.lan`), then the last host that worked, then always the Wi-Fi
    /// gateway. Every entry is validated and deduplicated; each is only a dial candidate that
    /// still has to pass the paired handshake.
    ///
    /// The gateway is a guess. Not taken where another paired phone was seen last (`otherPhoneHosts`): that phone
    /// counts each wrong key and locks this Mac out.
    public static func buildCandidates(
        isPaired: Bool,
        bonjourEndpoints: [EndpointCandidate],
        reportedEndpoints: [EndpointCandidate] = [],
        lastKnownHost: String?,
        wifiGatewayHost: String?,
        otherPhoneHosts: Set<String> = [],
        defaultPort: UInt16 = 27777,
    ) -> [EndpointCandidate] {
        guard isPaired else { return [] }

        var seen = Set<EndpointCandidate>()
        var result: [EndpointCandidate] = []

        func appendIfValid(_ host: String, _ port: UInt16) {
            guard port > 0, isAllowedPeerHost(host, allowLoopback: false) else { return }
            let clean = host.trimmingCharacters(in: .whitespacesAndNewlines)
            let ep = EndpointCandidate(host: clean, port: port)
            if seen.insert(ep).inserted {
                result.append(ep)
            }
        }

        let validBonjour = bonjourEndpoints.filter {
            $0.port > 0 && isAllowedPeerHost($0.host, allowLoopback: false)
        }
        // Prefer IPv4 mDNS answers over IPv6 link-local when both are present.
        for ep in validBonjour where !ep.host.contains(":") {
            appendIfValid(ep.host, ep.port)
        }
        for ep in validBonjour where ep.host.contains(":") {
            appendIfValid(ep.host, ep.port)
        }

        for ep in reportedEndpoints {
            appendIfValid(ep.host, ep.port)
        }

        if let lastKnownHost {
            appendIfValid(lastKnownHost, defaultPort)
        }

        // The Wi-Fi gateway (the phone when this Mac is on its hotspot) is always a candidate,
        // even when Bonjour answered: mDNS often goes quiet on Android hotspots (HANDOFF 5.1).
        // It is on a connected subnet by definition, so `dialableCandidates` keeps it (F-19).
        if let wifiGatewayHost, !otherPhoneHosts.contains(wifiGatewayHost) {
            appendIfValid(wifiGatewayHost, defaultPort)
        }

        return result
    }

    /// The tunnel runs to the Mac's own Wi-Fi default gateway, which means this Mac is on the
    /// phone's Mobile Hotspot (on a router network the gateway is the router, not the phone).
    public static func isPhoneHotspotLink(routeHost: String?, wifiGateway: String?) -> Bool {
        guard let route = routeHost?.trimmingCharacters(in: .whitespacesAndNewlines),
              let gateway = wifiGateway?.trimmingCharacters(in: .whitespacesAndNewlines),
              !route.isEmpty, isAllowedPeerHost(route, allowLoopback: false) else { return false }
        return route == gateway
    }

    /// This Mac's Wi-Fi runs through the phone's own Mobile Hotspot, whatever the tunnel's route
    /// (R-34): the Mac's Wi-Fi gateway is one of the phone's addresses. The phone's `sys.lan`
    /// answer (asked over USB too) lists them; the Wi-Fi route host and the last known LAN host
    /// count as well, for phones that predate `sys.lan` or have Wireless Mode off.
    public static func macIsOnPhoneHotspot(wifiGateway: String?, phoneHosts: [String],
                                           routeHost: String?, lastKnownHost: String?) -> Bool {
        guard let gateway = wifiGateway?.trimmingCharacters(in: .whitespacesAndNewlines),
              !gateway.isEmpty, isAllowedPeerHost(gateway, allowLoopback: false) else { return false }
        let known = phoneHosts + [routeHost, lastKnownHost].compactMap { $0 }
        return known.contains { $0.trimmingCharacters(in: .whitespacesAndNewlines) == gateway }
    }

    /// An active local interface name + RFC 1918 IPv4 address suitable for hosting QR pairing.
    public struct LocalInterfaceEndpoint: Equatable, Hashable, Sendable {
        public let name: String
        public let ip: String

        public init(name: String, ip: String) {
            self.name = name
            self.ip = ip
        }
    }

    /// Ranks active non-loopback RFC 1918 IPv4 interfaces for hosting QR pairing:
    /// 1. Active Wi-Fi (IEEE 802.11 interfaces / `en0`)
    /// 2. Secondary wired/tethered `en*` (Ethernet, USB-C, USB CDC/RNDIS)
    /// 3. `bridge*` (e.g. `bridge100`)
    /// 4. Other active non-loopback RFC 1918 IPv4 interfaces (e.g. USB-tether `utun*`)
    /// Always excludes `lo*`, `awdl*`, `llw*`, `gif*`, `stf*`, `ap*`, CGNAT `100.64/10`, and public IPs.
    public static func selectPreferredLocalInterfaces(
        interfaces: [(name: String, ip: String)],
        wifiInterfaceNames: Set<String> = ["en0"],
    ) -> [LocalInterfaceEndpoint] {
        let excludedPrefixes = ["lo", "awdl", "llw", "gif", "stf", "ap"]
        let wifiLower = Set(wifiInterfaceNames.map { $0.lowercased() })
        var ranked: [(priority: Int, name: String, ip: String)] = []
        for entry in interfaces {
            let lower = entry.name.lowercased()
            guard !lower.isEmpty, !excludedPrefixes.contains(where: { lower.hasPrefix($0) }) else {
                continue
            }
            guard !entry.ip.contains(":"), isPrivateRfc1918IPv4(entry.ip) else {
                continue
            }
            let priority: Int
            if wifiLower.contains(lower) {
                priority = 0
            } else if lower == "en0" {
                priority = 1
            } else if lower.hasPrefix("en") {
                priority = 2
            } else if lower.hasPrefix("bridge") {
                priority = 3
            } else {
                priority = 4
            }
            ranked.append((priority, lower, entry.ip))
        }
        ranked.sort { lhs, rhs in
            if lhs.priority != rhs.priority { return lhs.priority < rhs.priority }
            if lhs.name != rhs.name { return lhs.name < rhs.name }
            return lhs.ip < rhs.ip
        }
        var seen = Set<LocalInterfaceEndpoint>()
        return ranked.compactMap { item in
            let ep = LocalInterfaceEndpoint(name: item.name, ip: item.ip)
            return seen.insert(ep).inserted ? ep : nil
        }
    }

    /// Hardware class of a local interface, used for the QR panel interface badge and switcher.
    public enum InterfaceKind: Equatable, Sendable {
        case wifi
        case ethernet
        case bridge
        case tether

        public var displayName: String {
            switch self {
            case .wifi: return "Wi-Fi"
            case .ethernet: return "Ethernet"
            case .bridge: return "Bridge"
            case .tether: return "Tether"
            }
        }
    }

    /// Classifies a BSD interface name using the same rules as `selectPreferredLocalInterfaces`.
    public static func interfaceKind(
        forName name: String,
        wifiInterfaceNames: Set<String> = ["en0"],
    ) -> InterfaceKind {
        let lower = name.lowercased()
        let wifiLower = Set(wifiInterfaceNames.map { $0.lowercased() })
        if wifiLower.contains(lower) { return .wifi }
        if lower.hasPrefix("en") { return .ethernet }
        if lower.hasPrefix("bridge") { return .bridge }
        return .tether
    }

    /// Badge text such as `Wi-Fi (en0) · 192.168.1.20`.
    public static func interfaceBadge(
        for endpoint: LocalInterfaceEndpoint,
        wifiInterfaceNames: Set<String> = ["en0"],
    ) -> String {
        let kind = interfaceKind(forName: endpoint.name, wifiInterfaceNames: wifiInterfaceNames)
        return "\(kind.displayName) (\(endpoint.name)) · \(endpoint.ip)"
    }

    /// A local IPv4 interface with its netmask, for "which interface reaches this host" checks.
    public struct LocalSubnet: Equatable, Sendable {
        public let name: String
        public let ip: String
        public let netmask: String

        public init(name: String, ip: String, netmask: String) {
            self.name = name
            self.ip = ip
            self.netmask = netmask
        }
    }

    /// Candidates the Mac may dial: only addresses on a directly connected subnet (audit F-19). A
    /// remembered or reported RFC 1918 address from a network the Mac has left belongs to someone
    /// else's device, so it is dropped instead of tried last. IPv6 literals pass (link-scoped).
    public static func dialableCandidates(_ candidates: [EndpointCandidate], subnets: [LocalSubnet]) -> [EndpointCandidate] {
        candidates.filter { $0.host.contains(":") || interfaceContaining(host: $0.host, in: subnets) != nil }
    }

    /// Name of the interface whose subnet contains `host`, preferring the longest prefix.
    /// Nil when `host` is not on any directly connected IPv4 subnet (no route to it).
    public static func interfaceContaining(host: String, in subnets: [LocalSubnet]) -> String? {
        func v4(_ s: String) -> UInt32? {
            var a = in_addr()
            guard inet_pton(AF_INET, s.trimmingCharacters(in: .whitespaces), &a) == 1 else { return nil }
            return ntohl(a.s_addr)
        }
        guard let h = v4(host) else { return nil }
        var best: (name: String, bits: Int)?
        for s in subnets {
            guard let ip = v4(s.ip), let mask = v4(s.netmask), mask != 0, mask != 0xFFFF_FFFF || ip == h else { continue }
            guard ip & mask == h & mask else { continue }
            let bits = mask.nonzeroBitCount
            if best == nil || bits > best!.bits { best = (s.name, bits) }
        }
        return best?.name
    }

    /// What to call a LAN route in the UI, from the Mac interface that carries it.
    public enum RouteMedium: Equatable, Sendable {
        case wifi
        /// Phone USB tethering (USB cable carrying a network, not adb).
        case usbTether
        case ethernet
        case unknown

        public var label: String {
            switch self {
            case .wifi: return "Wi-Fi"
            case .usbTether: return "USB tether"
            case .ethernet: return "Ethernet"
            case .unknown: return "LAN"
            }
        }
    }

    /// `utun*`/`bridge*`/`en*` that is not the Wi-Fi radio: Android USB tethering shows up as an
    /// `en*` (RNDIS/NCM) or `utun*` interface on macOS.
    public static func routeMedium(interface: String?, wifiInterfaceNames: Set<String>, tetherInterfaceNames: Set<String> = []) -> RouteMedium {
        guard let name = interface?.lowercased() else { return .unknown }
        if wifiInterfaceNames.map({ $0.lowercased() }).contains(name) { return .wifi }
        if tetherInterfaceNames.map({ $0.lowercased() }).contains(name) || name.hasPrefix("utun") { return .usbTether }
        if name.hasPrefix("en") || name.hasPrefix("bridge") { return .ethernet }
        return .unknown
    }

    public static func selectPreferredLocalIPv4(
        interfaces: [(name: String, ip: String)],
        wifiInterfaceNames: Set<String> = ["en0"],
    ) -> [String] {
        var seen = Set<String>()
        return selectPreferredLocalInterfaces(interfaces: interfaces, wifiInterfaceNames: wifiInterfaceNames)
            .compactMap { seen.insert($0.ip).inserted ? $0.ip : nil }
    }

    private static func isAllowedIPv4(_ hostOrder: UInt32, allowLoopback: Bool) -> Bool {
        let b0 = (hostOrder >> 24) & 0xFF
        let b1 = (hostOrder >> 16) & 0xFF
        if b0 == 127 { return allowLoopback }
        if b0 == 10 { return true }
        if b0 == 172 && (16...31).contains(b1) { return true }
        if b0 == 192 && b1 == 168 { return true }
        if b0 == 169 && b1 == 254 { return true }
        return false
    }

    private static func isAllowedIPv6(_ addr: in6_addr, allowLoopback: Bool) -> Bool {
        var copy = addr
        return withUnsafeBytes(of: &copy) { raw -> Bool in
            guard raw.count == 16 else { return false }
            // Check IPv4-mapped ::ffff:w.x.y.z
            let isV4Mapped = (0..<10).allSatisfy { raw[$0] == 0 } && raw[10] == 0xFF && raw[11] == 0xFF
            if isV4Mapped {
                let v4 = (UInt32(raw[12]) << 24)
                    | (UInt32(raw[13]) << 16)
                    | (UInt32(raw[14]) << 8)
                    | UInt32(raw[15])
                return isAllowedIPv4(v4, allowLoopback: allowLoopback)
            }
            let isLoopback = (0..<15).allSatisfy { raw[$0] == 0 } && raw[15] == 1
            if isLoopback { return allowLoopback }
            let b0 = raw[0]
            let b1 = raw[1]
            // fc00::/7 ULA or fe80::/10 link-local unicast
            return (b0 & 0xFE) == 0xFC || (b0 == 0xFE && (b1 & 0xC0) == 0x80)
        }
    }

    private static func ntohl(_ value: UInt32) -> UInt32 {
        UInt32(bigEndian: value)
    }
}
