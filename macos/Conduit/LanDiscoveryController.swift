import ConduitHelpers
import Darwin
import dnssd
import Foundation
import Network
import SystemConfiguration

/// One selectable local interface for hosting the QR pairing listener.
struct PairingInterfaceOption: Identifiable, Equatable, Sendable {
    let endpoint: LanEndpointHelpers.LocalInterfaceEndpoint
    let kind: LanEndpointHelpers.InterfaceKind
    let badge: String

    var id: String { "\(endpoint.name)|\(endpoint.ip)" }
}

/// Pure local-network interface and Wi-Fi default-gateway inspection (no subprocesses, no outbound
/// telemetry).
enum LanHostInspector {
    private static let wifiNames = ComputedOnce<Set<String>> { wifiInterfaceNames() }

    /// `wifiInterfaceNames()` computed once and kept until the network path changes (R-05):
    /// `SCNetworkInterfaceCopyAll` is not something to call per render.
    static func cachedWifiInterfaceNames() -> Set<String> {
        wifiNames.value
    }

    static func invalidateWifiInterfaceNames() {
        wifiNames.invalidate()
    }

    /// Returns BSD interface names of hardware Wi-Fi (IEEE 802.11) interfaces on this Mac.
    static func wifiInterfaceNames() -> Set<String> {
        let interfaces = (SCNetworkInterfaceCopyAll() as? [SCNetworkInterface]) ?? []
        let names = interfaces.compactMap { iface -> String? in
            guard SCNetworkInterfaceGetInterfaceType(iface) == kSCNetworkInterfaceTypeIEEE80211 else {
                return nil
            }
            return SCNetworkInterfaceGetBSDName(iface) as String?
        }
        return names.isEmpty ? ["en0"] : Set(names)
    }

    /// Returns ranked active non-loopback RFC 1918 IPv4 `(interface, ip)` candidates: active Wi-Fi
    /// (`en0`) first, then secondary `en*` (Ethernet/USB), `bridge*`, and active tether `utun*`.
    static func localPrivateInterfaces() -> [LanEndpointHelpers.LocalInterfaceEndpoint] {
        var ifaddrPtr: UnsafeMutablePointer<ifaddrs>?
        guard getifaddrs(&ifaddrPtr) == 0, let first = ifaddrPtr else { return [] }
        defer { freeifaddrs(first) }

        var entries: [(name: String, ip: String)] = []
        var cursor: UnsafeMutablePointer<ifaddrs>? = first
        while let current = cursor {
            defer { cursor = current.pointee.ifa_next }
            let flags = Int32(current.pointee.ifa_flags)
            // IFF_RUNNING excludes interfaces that are administratively up but have no link
            // (e.g. a disassociated Wi-Fi radio still holding a stale DHCP lease).
            guard (flags & IFF_UP) != 0, (flags & IFF_RUNNING) != 0, (flags & IFF_LOOPBACK) == 0 else { continue }
            guard let addr = current.pointee.ifa_addr, addr.pointee.sa_family == sa_family_t(AF_INET) else {
                continue
            }
            var sin = addr.withMemoryRebound(to: sockaddr_in.self, capacity: 1) { $0.pointee }
            var buf = [CChar](repeating: 0, count: Int(INET_ADDRSTRLEN))
            guard inet_ntop(AF_INET, &sin.sin_addr, &buf, socklen_t(INET_ADDRSTRLEN)) != nil else {
                continue
            }
            let ipLen = buf.firstIndex(of: 0) ?? buf.count
            let ipBytes = buf[..<ipLen].map { UInt8(bitPattern: $0) }
            let ip = String(decoding: ipBytes, as: UTF8.self)
            let name = current.pointee.ifa_name.map { String(cString: $0) } ?? ""
            entries.append((name: name, ip: ip))
        }
        return LanEndpointHelpers.selectPreferredLocalInterfaces(
            interfaces: entries,
            wifiInterfaceNames: wifiInterfaceNames()
        )
    }

    /// Every up, running IPv4 interface with its netmask (loopback included).
    static func localSubnets() -> [LanEndpointHelpers.LocalSubnet] {
        var ifaddrPtr: UnsafeMutablePointer<ifaddrs>?
        guard getifaddrs(&ifaddrPtr) == 0, let first = ifaddrPtr else { return [] }
        defer { freeifaddrs(first) }
        func text(_ sa: UnsafeMutablePointer<sockaddr>?) -> String? {
            guard let sa, sa.pointee.sa_family == sa_family_t(AF_INET) else { return nil }
            var sin = sa.withMemoryRebound(to: sockaddr_in.self, capacity: 1) { $0.pointee }
            var buf = [CChar](repeating: 0, count: Int(INET_ADDRSTRLEN))
            guard inet_ntop(AF_INET, &sin.sin_addr, &buf, socklen_t(INET_ADDRSTRLEN)) != nil else { return nil }
            let len = buf.firstIndex(of: 0) ?? buf.count
            return String(decoding: buf[..<len].map { UInt8(bitPattern: $0) }, as: UTF8.self)
        }
        var out: [LanEndpointHelpers.LocalSubnet] = []
        var cursor: UnsafeMutablePointer<ifaddrs>? = first
        while let cur = cursor {
            defer { cursor = cur.pointee.ifa_next }
            let flags = Int32(cur.pointee.ifa_flags)
            guard (flags & IFF_UP) != 0, (flags & IFF_RUNNING) != 0,
                  let ip = text(cur.pointee.ifa_addr), let mask = text(cur.pointee.ifa_netmask) else { continue }
            let name = cur.pointee.ifa_name.map { String(cString: $0) } ?? ""
            out.append(.init(name: name, ip: ip, netmask: mask))
        }
        return out
    }

    /// The Mac interface that reaches `host` directly, if any.
    static func interface(reaching host: String) -> String? {
        LanEndpointHelpers.interfaceContaining(host: host, in: localSubnets())
    }

    /// Ranked QR-pairing candidates with display badges (`Wi-Fi (en0) · 192.168.1.20`).
    /// Active IEEE 802.11 interfaces always sort before `en*` Ethernet and `bridge*` gateways.
    static func pairingInterfaceOptions() -> [PairingInterfaceOption] {
        let wifiNames = wifiInterfaceNames()
        return localPrivateInterfaces().map { ep in
            PairingInterfaceOption(
                endpoint: ep,
                kind: LanEndpointHelpers.interfaceKind(forName: ep.name, wifiInterfaceNames: wifiNames),
                badge: LanEndpointHelpers.interfaceBadge(for: ep, wifiInterfaceNames: wifiNames)
            )
        }
    }

    /// Reads the current macOS Wi-Fi default gateway IPv4 via `SCDynamicStore` (which equals the
    /// Android phone's SoftAP IP when this Mac joins the phone's Mobile Hotspot).
    static func wifiDefaultGatewayIPv4() -> String? {
        guard let store = SCDynamicStoreCreate(nil, "com.conduit.mac.gateway" as CFString, nil, nil) else {
            return nil
        }

        let wifiBsdNames: Set<String> = Set(
            ((SCNetworkInterfaceCopyAll() as? [SCNetworkInterface]) ?? []).compactMap { iface in
                guard SCNetworkInterfaceGetInterfaceType(iface) == kSCNetworkInterfaceTypeIEEE80211 else {
                    return nil
                }
                return SCNetworkInterfaceGetBSDName(iface) as String?
            }
        )

        // Inspect Global/IPv4 first if primary interface is Wi-Fi (or IEEE80211 match unavailable).
        if let global = SCDynamicStoreCopyValue(store, "State:/Network/Global/IPv4" as CFString) as? [String: Any],
           let primaryIface = global["PrimaryInterface"] as? String,
           let router = global["Router"] as? String,
           (wifiBsdNames.contains(primaryIface) || (wifiBsdNames.isEmpty && primaryIface.hasPrefix("en"))),
           LanEndpointHelpers.isAllowedPeerHost(router, allowLoopback: false)
        {
            return router
        }

        // Also scan active IPv4 services bound to any IEEE80211 BSD interface (works even alongside VPNs).
        if let serviceKeys = SCDynamicStoreCopyKeyList(store, "State:/Network/Service/[^/]+/IPv4" as CFString) as? [String] {
            for key in serviceKeys {
                guard let dict = SCDynamicStoreCopyValue(store, key as CFString) as? [String: Any],
                      let ifName = dict["InterfaceName"] as? String,
                      wifiBsdNames.contains(ifName),
                      let router = dict["Router"] as? String,
                      LanEndpointHelpers.isAllowedPeerHost(router, allowLoopback: false)
                else {
                    continue
                }
                return router
            }
        }

        return nil
    }

    /// This Mac's IPv4 default router, whatever interface carries it.
    static func defaultGatewayIPv4() -> String? {
        guard let store = SCDynamicStoreCreate(nil, "com.conduit.mac.gateway" as CFString, nil, nil),
              let global = SCDynamicStoreCopyValue(store, "State:/Network/Global/IPv4" as CFString) as? [String: Any]
        else {
            return nil
        }
        return global["Router"] as? String
    }

    /// The device one hop past this Mac's router: the phone, when it tethers that router.
    ///
    /// Sends one ICMP echo with TTL 2 toward TEST-NET-1 (never routed on the internet) from an
    /// unprivileged ICMP datagram socket and returns the source of the matching Time Exceeded,
    /// when it is usable (RFC 1918 and not this Mac's own gateway). Blocks up to `timeout`;
    /// never call it on the main actor.
    static func upstreamHopIPv4(timeout: TimeInterval = 1.0) -> String? {
        let fd = socket(AF_INET, SOCK_DGRAM, IPPROTO_ICMP)
        guard fd >= 0 else { return nil }
        defer { close(fd) }

        var ttl = LanEndpointHelpers.upstreamProbeTTL
        guard setsockopt(fd, IPPROTO_IP, IP_TTL, &ttl, socklen_t(MemoryLayout<Int32>.size)) == 0 else {
            return nil
        }
        var slice = timeval(tv_sec: 0, tv_usec: 200_000)
        _ = setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &slice, socklen_t(MemoryLayout<timeval>.size))

        let identifier = UInt16.random(in: 1...UInt16.max)
        let sequence: UInt16 = 1
        let packet = LanEndpointHelpers.icmpEchoRequest(identifier: identifier, sequence: sequence)

        var dst = sockaddr_in()
        dst.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        dst.sin_family = sa_family_t(AF_INET)
        guard inet_pton(AF_INET, LanEndpointHelpers.upstreamProbeTarget, &dst.sin_addr) == 1 else { return nil }
        let sent = packet.withUnsafeBytes { bytes in
            withUnsafePointer(to: &dst) {
                $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                    sendto(fd, bytes.baseAddress, bytes.count, 0, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
                }
            }
        }
        guard sent == packet.count else { return nil }

        let deadline = Date().addingTimeInterval(timeout)
        var buffer = [UInt8](repeating: 0, count: 1500)
        while Date() < deadline {
            var from = sockaddr_in()
            var fromLen = socklen_t(MemoryLayout<sockaddr_in>.size)
            let received = buffer.withUnsafeMutableBytes { bytes in
                withUnsafeMutablePointer(to: &from) {
                    $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                        recvfrom(fd, bytes.baseAddress, bytes.count, 0, $0, &fromLen)
                    }
                }
            }
            if received < 0 {
                if errno == EAGAIN || errno == EWOULDBLOCK || errno == EINTR { continue }
                return nil
            }
            guard LanEndpointHelpers.isTimeExceededReply(
                Array(buffer[0..<received]), identifier: identifier, sequence: sequence
            ) else {
                continue
            }
            var text = [CChar](repeating: 0, count: Int(INET_ADDRSTRLEN))
            guard inet_ntop(AF_INET, &from.sin_addr, &text, socklen_t(INET_ADDRSTRLEN)) != nil else { return nil }
            let len = text.firstIndex(of: 0) ?? text.count
            let hop = String(decoding: text[..<len].map { UInt8(bitPattern: $0) }, as: UTF8.self)
            return LanEndpointHelpers.usableUpstreamHop(hop, defaultGateway: defaultGatewayIPv4())
        }
        return nil
    }
}

/// Resolves a single `_conduit._tcp` service using Darwin `dnssd` (`DNSServiceResolve` +
/// `DNSServiceGetAddrInfo`) strictly matching TXT `id == pairedPeerId && v == "3"`, without
/// opening any probe TCP socket to the peer.
private final class DnssdServiceResolver: @unchecked Sendable {
    struct ServiceIdentity: Hashable, Sendable {
        let name: String
        let type: String
        let domain: String
    }

    private let queue: DispatchQueue
    private let service: ServiceIdentity
    private let interfaceIndex: UInt32
    private let expectedPeerId: String
    private let onResolved: ([LanEndpointHelpers.EndpointCandidate]) -> Void

    private var resolveRef: DNSServiceRef?
    private var resolveSource: DispatchSourceRead?
    private var addrRefs: [DNSServiceRef] = []
    private var addrSources: [DispatchSourceRead] = []
    private var resolvedCandidates: [LanEndpointHelpers.EndpointCandidate] = []
    private var resolvedPort: UInt16 = 0
    private var finished = false
    /// +1 on `self` while any DNS-SD ref can still call back (F-05). Taken before the first
    /// `DNSServiceResolve`, released once in `teardown`, after every ref is deallocated.
    private var callbackContext = RetainedCallbackContext<DnssdServiceResolver>()

    init(
        service: ServiceIdentity,
        interfaceIndex: UInt32,
        expectedPeerId: String,
        queue: DispatchQueue,
        onResolved: @escaping ([LanEndpointHelpers.EndpointCandidate]) -> Void
    ) {
        self.service = service
        self.interfaceIndex = interfaceIndex
        self.expectedPeerId = expectedPeerId
        self.queue = queue
        self.onResolved = onResolved
    }

    func start() {
        queue.async { [weak self] in
            self?.startOnQueue()
        }
    }

    /// Captures `self` strongly: the caller drops its reference right after, and teardown must
    /// run regardless (F-05).
    func cancel() {
        queue.async {
            self.teardown(emit: false)
        }
    }

    deinit {
        // Normally teardown already ran (the retained context keeps `self` alive until then).
        // This only covers a resolver that never started; free whatever is left, synchronously.
        resolveSource?.cancel()
        if let ref = resolveRef { DNSServiceRefDeallocate(ref) }
        addrSources.forEach { $0.cancel() }
        addrRefs.forEach { DNSServiceRefDeallocate($0) }
    }

    private func startOnQueue() {
        guard !finished else { return }
        var ref: DNSServiceRef?
        let context = callbackContext.retain(self)
        let err = service.name.withCString { cName in
            service.type.withCString { cType in
                service.domain.withCString { cDom in
                    DNSServiceResolve(
                        &ref,
                        0,
                        interfaceIndex,
                        cName,
                        cType,
                        cDom,
                        Self.resolveCallback,
                        context
                    )
                }
            }
        }
        guard err == kDNSServiceErr_NoError, let activeRef = ref else {
            teardown(emit: true)
            return
        }
        resolveRef = activeRef
        resolveSource = attachReadSource(for: activeRef)

        queue.asyncAfter(deadline: .now() + 4.0) { [weak self] in
            self?.teardown(emit: true)
        }
    }

    private func attachReadSource(for ref: DNSServiceRef) -> DispatchSourceRead? {
        let fd = DNSServiceRefSockFD(ref)
        guard fd >= 0 else { return nil }
        let source = DispatchSource.makeReadSource(fileDescriptor: fd, queue: queue)
        source.setEventHandler {
            DNSServiceProcessResult(ref)
        }
        source.resume()
        return source
    }

    private func teardown(emit: Bool) {
        if let src = resolveSource {
            src.cancel()
            resolveSource = nil
        }
        if let ref = resolveRef {
            DNSServiceRefDeallocate(ref)
            resolveRef = nil
        }
        for src in addrSources {
            src.cancel()
        }
        addrSources.removeAll()
        for ref in addrRefs {
            DNSServiceRefDeallocate(ref)
        }
        addrRefs.removeAll()

        if emit && !finished {
            finished = true
            onResolved(resolvedCandidates)
        } else {
            finished = true
        }
        // Every ref is gone, so no callback can arrive any more: drop the context's retain last.
        // A callback that called teardown still holds its own reference until it returns.
        callbackContext.release()
    }

    private func handleResolved(
        ifaceIdx: UInt32,
        hostTarget: String,
        portNetworkOrder: UInt16,
        txtData: Data
    ) {
        guard !finished else { return }
        resolveSource?.cancel()
        resolveSource = nil
        if let ref = resolveRef {
            DNSServiceRefDeallocate(ref)
            resolveRef = nil
        }

        let txt = LanEndpointHelpers.parseTxtRecord(txtData)
        guard LanEndpointHelpers.matchesPairedTxtRecord(txt, pairedPeerId: expectedPeerId) else {
            teardown(emit: true)
            return
        }

        let port = UInt16(bigEndian: portNetworkOrder)
        guard port > 0 else {
            teardown(emit: true)
            return
        }
        resolvedPort = port

        var addrRef: DNSServiceRef?
        guard let context = callbackContext.pointer else {
            teardown(emit: true)
            return
        }
        let proto = DNSServiceProtocol(kDNSServiceProtocol_IPv4 | kDNSServiceProtocol_IPv6)
        let err = hostTarget.withCString { cHost in
            DNSServiceGetAddrInfo(
                &addrRef,
                0,
                ifaceIdx,
                proto,
                cHost,
                Self.addrInfoCallback,
                context
            )
        }
        guard err == kDNSServiceErr_NoError, let activeAddr = addrRef else {
            teardown(emit: true)
            return
        }
        guard let src = attachReadSource(for: activeAddr) else {
            DNSServiceRefDeallocate(activeAddr)
            teardown(emit: true)
            return
        }
        addrRefs.append(activeAddr)
        addrSources.append(src)
    }

    private func handleAddrInfo(flags: DNSServiceFlags, address: UnsafePointer<sockaddr>?) {
        guard !finished else { return }
        if let address, let ip = Self.numericIP(address), LanEndpointHelpers.isAllowedPeerHost(ip, allowLoopback: false) {
            let ep = LanEndpointHelpers.EndpointCandidate(host: ip, port: resolvedPort)
            if !resolvedCandidates.contains(ep) {
                resolvedCandidates.append(ep)
            }
        }
        if (flags & DNSServiceFlags(kDNSServiceFlagsMoreComing)) == 0 {
            teardown(emit: true)
        }
    }

    private static func numericIP(_ address: UnsafePointer<sockaddr>) -> String? {
        switch Int32(address.pointee.sa_family) {
        case AF_INET:
            var sin = address.withMemoryRebound(to: sockaddr_in.self, capacity: 1) { $0.pointee }
            var buf = [CChar](repeating: 0, count: Int(INET_ADDRSTRLEN))
            guard inet_ntop(AF_INET, &sin.sin_addr, &buf, socklen_t(INET_ADDRSTRLEN)) != nil else {
                return nil
            }
            let len = buf.firstIndex(of: 0) ?? buf.count
            return String(decoding: buf[..<len].map { UInt8(bitPattern: $0) }, as: UTF8.self)
        case AF_INET6:
            var sin6 = address.withMemoryRebound(to: sockaddr_in6.self, capacity: 1) { $0.pointee }
            var buf = [CChar](repeating: 0, count: Int(INET6_ADDRSTRLEN))
            guard inet_ntop(AF_INET6, &sin6.sin6_addr, &buf, socklen_t(INET6_ADDRSTRLEN)) != nil else {
                return nil
            }
            let len = buf.firstIndex(of: 0) ?? buf.count
            return String(decoding: buf[..<len].map { UInt8(bitPattern: $0) }, as: UTF8.self)
        default:
            return nil
        }
    }

    private static let resolveCallback: DNSServiceResolveReply = {
        _, _, interfaceIndex, errorCode, _, hostTarget, port, txtLen, txtRecord, context in
        guard let context else { return }
        let resolver = Unmanaged<DnssdServiceResolver>.fromOpaque(context).takeUnretainedValue()
        guard errorCode == kDNSServiceErr_NoError, let hostTarget else {
            resolver.teardown(emit: true)
            return
        }
        let target = String(cString: hostTarget)
        let txtData: Data
        if let txtRecord, txtLen > 0 {
            txtData = Data(bytes: txtRecord, count: Int(txtLen))
        } else {
            txtData = Data()
        }
        resolver.handleResolved(
            ifaceIdx: interfaceIndex,
            hostTarget: target,
            portNetworkOrder: port,
            txtData: txtData
        )
    }

    private static let addrInfoCallback: DNSServiceGetAddrInfoReply = {
        _, flags, _, errorCode, _, address, _, context in
        guard let context else { return }
        let resolver = Unmanaged<DnssdServiceResolver>.fromOpaque(context).takeUnretainedValue()
        if errorCode != kDNSServiceErr_NoError {
            resolver.teardown(emit: true)
            return
        }
        resolver.handleAddrInfo(flags: flags, address: address)
    }
}

/// Discovers paired Android peers on the local network using:
/// 1. Bonjour (`NWBrowser` + Darwin `dnssd` TXT `id == pairedPeerId` matching; never opens probe TCP)
/// 2. The addresses the phone reports over the authenticated session (`sys.lan`, normally asked
///    over USB), kept after the cable is pulled so failover has somewhere to go without mDNS
/// 3. Persisted last-known private IPv4 (learned during pairing or previous LAN session)
/// 4. Current macOS Wi-Fi default gateway IPv4 (Android Mobile Hotspot), only when paired.
/// 5. Opt-in: the phone one hop past this Mac's router (the phone tethers that router), found by a
///    TTL-2 ICMP probe toward TEST-NET-1 and probed again while disconnected, since its tether
///    address changes every tethering session. Used only behind the router it was found through.
/// Every candidate still has to pass the paired handshake before it carries anything.
@MainActor
final class LanDiscoveryController: ObservableObject {
    @Published private(set) var localNetworkDenied = false
    @Published private(set) var resolvedBonjourCount = 0
    @Published private(set) var lastDiscoveryError: String?
    /// The phone's last `sys.lan` answer; nil until asked, or for a phone that predates it.
    @Published private(set) var phoneLan: PhoneLanStatus?
    /// Opt-in: look for the phone one hop past this Mac's router. Off by default: on other
    /// networks the second hop is somebody else's router.
    @Published private(set) var findPhoneBehindRouter: Bool
    /// The phone's address one hop past the router, once found; dropped when the Mac's default
    /// gateway changes (a different network), kept when a probe simply gets no answer.
    @Published private(set) var upstreamHopHost: String?
    /// The Mac's default gateway when `upstreamHopHost` was found.
    private var upstreamHopGateway: String?
    /// How often the second hop is probed again while the tunnel is down.
    private static let upstreamProbeInterval: Duration = .seconds(15)
    private var upstreamProbeTask: Task<Void, Never>?
    private var upstreamProbeInFlight = false
    private var tunnelActive = false

    var onChange: (() -> Void)?

    private let tunnel: TunnelModel
    private let dnssdQueue = DispatchQueue(label: "com.conduit.mac.discovery", qos: .utility)

    private var browser: NWBrowser?
    private var pathMonitor: NWPathMonitor?
    private var gatewayRecheck: Task<Void, Never>?
    private var pairedPeerId: String?
    private var lastKnownHost: String?
    /// This Mac's Wi-Fi default gateway: the phone itself when the Mac is on its Mobile Hotspot.
    /// Kept current by the path monitor whatever the tunnel's route.
    private(set) var wifiGatewayHost: String?

    /// The Mac reaches the network through the paired phone's Mobile Hotspot (R-34). Keyed on the
    /// Wi-Fi gateway and the phone's addresses, not on the tunnel route, so it stays true while the
    /// tunnel runs over USB.
    var macIsOnPhoneHotspot: Bool {
        var routeHost: String?
        if case .wifi(let host, _) = tunnel.activeRoute { routeHost = host }
        return LanEndpointHelpers.macIsOnPhoneHotspot(
            wifiGateway: wifiGatewayHost, phoneHosts: phoneLan?.hosts ?? [],
            routeHost: routeHost, lastKnownHost: pairedPeerId == nil ? nil : lastKnownHost)
    }
    private var client: ConduitClient?
    private var lanStatusTask: Task<Void, Never>?
    /// How often `sys.lan` is asked again while connected (Wireless Mode or the phone's
    /// networks may change at any time).
    private static let lanStatusInterval: Duration = .seconds(30)
    private var currentBonjourResults: Set<DnssdServiceResolver.ServiceIdentity> = []
    private var resolvedByService: [DnssdServiceResolver.ServiceIdentity: [LanEndpointHelpers.EndpointCandidate]] = [:]
    private var activeResolvers: [DnssdServiceResolver.ServiceIdentity: DnssdServiceResolver] = [:]

    init(tunnel: TunnelModel) {
        self.tunnel = tunnel
        self.findPhoneBehindRouter = UserDefaults.standard.bool(forKey: DefaultsKey.findPhoneBehindRouter.rawValue)
    }

    func start() {
        startPathMonitorIfNeeded()
        refreshMetadataAndPush()
        startUpstreamProbeLoopIfNeeded()
    }

    func stop() {
        stopBrowser()
        pathMonitor?.cancel()
        pathMonitor = nil
        upstreamProbeTask?.cancel()
        upstreamProbeTask = nil
    }

    // MARK: Phone behind this Mac's router

    func setFindPhoneBehindRouter(_ enabled: Bool) {
        guard enabled != findPhoneBehindRouter else { return }
        findPhoneBehindRouter = enabled
        UserDefaults.standard.set(enabled, forKey: DefaultsKey.findPhoneBehindRouter.rawValue)
        if enabled {
            startUpstreamProbeLoopIfNeeded()
            probeUpstreamHop()
        } else {
            upstreamProbeTask?.cancel()
            upstreamProbeTask = nil
            upstreamHopHost = nil
            upstreamHopGateway = nil
            pushCurrentCandidates()
        }
    }

    /// Probes again every `upstreamProbeInterval` while enabled and disconnected: the phone's
    /// tether address changes whenever it tethers again, while this Mac's own network does not.
    private func startUpstreamProbeLoopIfNeeded() {
        guard findPhoneBehindRouter, upstreamProbeTask == nil else { return }
        upstreamProbeTask = Task { [weak self] in
            while !Task.isCancelled {
                guard let self else { return }
                if !self.tunnelActive {
                    self.probeUpstreamHop()
                }
                try? await Task.sleep(for: Self.upstreamProbeInterval)
            }
        }
    }

    /// One TTL-2 probe off the main actor. Never on the phone's own hotspot: there hop 1 is the
    /// phone and hop 2 is the carrier's network.
    private func probeUpstreamHop() {
        guard findPhoneBehindRouter, pairedPeerId != nil, !upstreamProbeInFlight, !macIsOnPhoneHotspot else {
            return
        }
        upstreamProbeInFlight = true
        Task.detached(priority: .utility) { [weak self] in
            let gateway = LanHostInspector.defaultGatewayIPv4()
            let hop = LanHostInspector.upstreamHopIPv4()
            await MainActor.run { [weak self] in
                guard let self else { return }
                self.upstreamProbeInFlight = false
                // No answer (phone rebooting, cable out) keeps the last address on this network.
                guard self.findPhoneBehindRouter, let hop else { return }
                guard hop != self.upstreamHopHost || gateway != self.upstreamHopGateway else { return }
                self.upstreamHopHost = hop
                self.upstreamHopGateway = gateway
                self.pushCurrentCandidates()
            }
        }
    }

    /// The Mac's default gateway changed: a hop found behind another router is not dialed.
    private func dropUpstreamHopIfGatewayChanged(_ gateway: String?) {
        guard upstreamHopHost != nil, gateway != upstreamHopGateway else { return }
        upstreamHopHost = nil
        upstreamHopGateway = nil
    }

    func updatePairing(peerId: String?, lastKnownHost: String?) {
        let peerChanged = (pairedPeerId != peerId)
        self.pairedPeerId = peerId
        self.lastKnownHost = lastKnownHost
        if peerChanged { phoneLan = nil }

        if peerId == nil {
            stopBrowser()
            tunnel.setLanEndpoints([])
            onChange?()
            return
        }

        if peerChanged || browser == nil {
            restartBrowser()
        }
        refreshGatewayAndPush()
        probeUpstreamHop()
    }

    /// Called the instant QR / code pairing succeeds: seeds `remoteHost` as the last-known peer,
    /// pushes candidates synchronously (before mDNS answers), and restarts Bonjour browsing so
    /// the freshly advertised `_conduit._tcp` record for the new `peerId` is picked up.
    func restartAfterPairing(peerId: String, remoteHost: String?) {
        pairedPeerId = peerId
        if let host = remoteHost?.trimmingCharacters(in: .whitespacesAndNewlines),
           LanEndpointHelpers.isAllowedPeerHost(host, allowLoopback: false)
        {
            lastKnownHost = host
        }
        startPathMonitorIfNeeded()
        restartBrowser()
        pushCurrentCandidates()
        refreshGatewayAndPush()
    }

    // MARK: Phone-reported addresses (`sys.lan`)

    func attach(_ client: ConduitClient) {
        self.client = client
    }

    /// The client was shut down (R-01): cancel its subscriptions and let go of it.
    func detach() {
        lanStatusTask?.cancel()
        lanStatusTask = nil
        client = nil
    }

    /// Asks `sys.lan` as soon as the tunnel is up (normally over USB), then every 30 s while it
    /// stays up. The last answer is kept when the tunnel drops: that is when failover needs it.
    func connectionChanged(active: Bool) {
        tunnelActive = active
        guard active else {
            lanStatusTask?.cancel()
            lanStatusTask = nil
            // The phone may have tethered again with a new address: look right away.
            probeUpstreamHop()
            return
        }
        guard lanStatusTask == nil, client != nil else { return }
        lanStatusTask = Task { [weak self] in
            while !Task.isCancelled {
                guard let self, let client = self.client else { return }
                do {
                    let status = try await client.getLanStatus()
                    guard !Task.isCancelled else { return }
                    self.applyLanStatus(status)
                } catch ConduitError.Remote(let status) where status == 404 {
                    // A phone without `sys.lan`: Bonjour, the last host and the gateway still apply.
                    return
                } catch {
                    // Not reachable right now; keep the last answer.
                }
                try? await Task.sleep(for: Self.lanStatusInterval)
            }
        }
    }

    private func applyLanStatus(_ status: PhoneLanStatus) {
        guard status != phoneLan else { return }
        phoneLan = status
        pushCurrentCandidates()
    }

    /// Only while the phone's listener is up: with Wireless Mode off nothing answers there.
    private var reportedEndpoints: [LanEndpointHelpers.EndpointCandidate] {
        guard let lan = phoneLan, lan.wirelessEnabled, lan.listening, lan.port > 0 else { return [] }
        return lan.hosts.map { .init(host: $0, port: lan.port) }
    }

    func updateLastKnownHost(_ host: String?) {
        guard let clean = host?.trimmingCharacters(in: .whitespacesAndNewlines),
              LanEndpointHelpers.isAllowedPeerHost(clean, allowLoopback: false),
              clean != lastKnownHost
        else {
            return
        }
        lastKnownHost = clean
        pushCurrentCandidates()
    }

    func refreshMetadataAndPush() {
        Task.detached(priority: .utility) { [weak self] in
            let creds = try? SessionSecretStore.loadCredentials()
            let gateway = LanHostInspector.wifiDefaultGatewayIPv4()
            await MainActor.run { [weak self] in
                guard let self else { return }
                self.wifiGatewayHost = gateway
                self.updatePairing(peerId: creds?.peerId, lastKnownHost: creds?.lastLanHost)
            }
        }
    }

    /// The cable was pulled: dial Wi-Fi with the addresses of right now. The Mac may have joined
    /// the phone's hotspot (or a new Wi-Fi) since the last path update or `sys.lan` answer, and
    /// a stale, empty list would leave Auto waiting instead of failing over.
    func usbDetached() {
        guard pairedPeerId != nil else { return }
        LanHostInspector.invalidateWifiInterfaceNames()
        refreshGatewayAndPush()
        probeUpstreamHop()
    }

    private func refreshGatewayAndPush() {
        dnssdQueue.async { [weak self] in
            let gateway = LanHostInspector.wifiDefaultGatewayIPv4()
            Task { @MainActor [weak self] in
                guard let self else { return }
                self.wifiGatewayHost = gateway
                self.pushCurrentCandidates()
            }
        }
    }

    private func startPathMonitorIfNeeded() {
        guard pathMonitor == nil else { return }
        let monitor = NWPathMonitor()
        monitor.pathUpdateHandler = { [weak self] _ in
            let gateway = LanHostInspector.wifiDefaultGatewayIPv4()
            let defaultGateway = LanHostInspector.defaultGatewayIPv4()
            Task { @MainActor [weak self] in
                guard let self else { return }
                self.wifiGatewayHost = gateway
                self.dropUpstreamHopIfGatewayChanged(defaultGateway)
                self.tunnel.networkPathChanged()
                if self.pairedPeerId != nil {
                    self.pushCurrentCandidates()
                    // The path often changes before DHCP has set the address and router: read
                    // them once more when they have settled.
                    self.gatewayRecheck?.cancel()
                    self.gatewayRecheck = Task { [weak self] in
                        try? await Task.sleep(for: .seconds(2))
                        guard !Task.isCancelled else { return }
                        self?.refreshGatewayAndPush()
                        self?.probeUpstreamHop()
                    }
                }
            }
        }
        monitor.start(queue: dnssdQueue)
        pathMonitor = monitor
    }

    private func restartBrowser() {
        stopBrowser()
        guard pairedPeerId != nil else { return }

        let params = NWParameters.tcp
        params.includePeerToPeer = true
        let descriptor = NWBrowser.Descriptor.bonjourWithTXTRecord(type: "_conduit._tcp", domain: nil)
        let nwBrowser = NWBrowser(for: descriptor, using: params)

        nwBrowser.stateUpdateHandler = { [weak self] state in
            Task { @MainActor [weak self] in
                self?.handleBrowserState(state)
            }
        }
        nwBrowser.browseResultsChangedHandler = { [weak self] results, _ in
            Task { @MainActor [weak self] in
                self?.handleBrowseResults(results)
            }
        }
        nwBrowser.start(queue: dnssdQueue)
        browser = nwBrowser
    }

    private func stopBrowser() {
        browser?.cancel()
        browser = nil
        for resolver in activeResolvers.values {
            resolver.cancel()
        }
        activeResolvers.removeAll()
        currentBonjourResults.removeAll()
        resolvedByService.removeAll()
        resolvedBonjourCount = 0
    }

    private func handleBrowserState(_ state: NWBrowser.State) {
        switch state {
        case .ready:
            localNetworkDenied = false
            lastDiscoveryError = nil
        case .waiting(let err), .failed(let err):
            let denied = Self.isLocalNetworkPolicyError(err)
            localNetworkDenied = denied
            lastDiscoveryError = denied
                ? "Local Network permission denied. Enable Conduit in System Settings > Privacy & Security > Local Network."
                : err.localizedDescription
        default:
            break
        }
        onChange?()
    }

    private func handleBrowseResults(_ results: Set<NWBrowser.Result>) {
        guard let peerId = pairedPeerId else { return }

        var matchedIdentities = Set<DnssdServiceResolver.ServiceIdentity>()
        var unmatchedRemoved: [DnssdServiceResolver.ServiceIdentity] = []

        for result in results {
            guard case .service(let name, let type, let domain, let iface) = result.endpoint else {
                continue
            }
            if case .bonjour(let txt) = result.metadata {
                let dict = txt.dictionary
                guard LanEndpointHelpers.matchesPairedTxtRecord(dict, pairedPeerId: peerId) else {
                    continue
                }
            }
            let identity = DnssdServiceResolver.ServiceIdentity(name: name, type: type, domain: domain)
            matchedIdentities.insert(identity)

            if activeResolvers[identity] == nil && resolvedByService[identity] == nil {
                let ifIdx = UInt32(iface?.index ?? 0)
                let resolver = DnssdServiceResolver(
                    service: identity,
                    interfaceIndex: ifIdx,
                    expectedPeerId: peerId,
                    queue: dnssdQueue
                ) { [weak self] candidates in
                    Task { @MainActor [weak self] in
                        guard let self, self.pairedPeerId == peerId else { return }
                        self.activeResolvers.removeValue(forKey: identity)
                        if self.currentBonjourResults.contains(identity) && !candidates.isEmpty {
                            self.resolvedByService[identity] = candidates
                        } else {
                            self.resolvedByService.removeValue(forKey: identity)
                        }
                        self.pushCurrentCandidates()
                    }
                }
                activeResolvers[identity] = resolver
                resolver.start()
            }
        }

        for old in resolvedByService.keys where !matchedIdentities.contains(old) {
            unmatchedRemoved.append(old)
        }
        for key in unmatchedRemoved {
            resolvedByService.removeValue(forKey: key)
        }
        for (key, resolver) in activeResolvers where !matchedIdentities.contains(key) {
            resolver.cancel()
            activeResolvers.removeValue(forKey: key)
        }

        currentBonjourResults = matchedIdentities
        pushCurrentCandidates()
    }

    private func pushCurrentCandidates() {
        let bonjourList = resolvedByService.values.flatMap { $0 }
        resolvedBonjourCount = bonjourList.count
        let candidates = LanEndpointHelpers.buildCandidates(
            isPaired: pairedPeerId != nil,
            bonjourEndpoints: bonjourList,
            reportedEndpoints: reportedEndpoints,
            lastKnownHost: lastKnownHost,
            wifiGatewayHost: wifiGatewayHost,
            defaultPort: 27777
        )
        // Only addresses on a network this Mac is connected to are dialled (F-19): a stale one (an
        // old hotspot, an unplugged USB tether) now belongs to some other device. The gateway
        // (kept by `buildCandidates`) is always on one.
        let routable = LanEndpointHelpers.dialableCandidates(candidates, subnets: LanHostInspector.localSubnets())
        // The phone one hop past this Mac's router (opt-in): found on this network now, behind
        // the router the Mac still uses, so it is not a remembered off-subnet address (F-19).
        let hop = (pairedPeerId != nil && findPhoneBehindRouter) ? upstreamHopHost : nil
        let dialList = LanEndpointHelpers.appendingUpstreamHop(routable, hop: hop)
        let ffiEndpoints = dialList.map { LanEndpoint(host: $0.host, port: $0.port) }
        tunnel.setLanEndpoints(ffiEndpoints)
        onChange?()
    }

    private static func isLocalNetworkPolicyError(_ error: NWError) -> Bool {
        switch error {
        case .posix(let code):
            return code == .EPERM || code == .EACCES
        case .dns(let code):
            return code == DNSServiceErrorType(kDNSServiceErr_PolicyDenied)
        default:
            return false
        }
    }
}
