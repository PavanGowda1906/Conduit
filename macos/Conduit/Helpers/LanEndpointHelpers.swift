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
    public static func matchesPairedTxtRecord(_ txt: [String: String], pairedPeerId: String) -> Bool {
        guard !pairedPeerId.isEmpty else { return false }
        return txt["v"] == "3" && txt["id"] == pairedPeerId
    }

    /// Builds prioritized, deduplicated, allowlist-validated candidate LAN endpoints:
    /// 1. Verified Bonjour/mDNS resolved endpoints (IPv4 preferred before IPv6)
    /// 2. Persisted `lastKnownHost`
    /// 3. Current Wi-Fi default gateway IPv4 ONLY when paired and no Bonjour peer answered.
    public static func buildCandidates(
        isPaired: Bool,
        bonjourEndpoints: [EndpointCandidate],
        lastKnownHost: String?,
        wifiGatewayHost: String?,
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

        if let lastKnownHost {
            appendIfValid(lastKnownHost, defaultPort)
        }

        if validBonjour.isEmpty, let wifiGatewayHost {
            appendIfValid(wifiGatewayHost, defaultPort)
        }

        return result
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
