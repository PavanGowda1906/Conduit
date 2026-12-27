import Foundation

/// Which network cable of this Mac Conduit may use for the phone ("Use the Network Cable").
///
/// macOS sends everything over its first network service, usually Wi-Fi, even with Ethernet on the
/// same router. Conduit ties its own connections to the cable instead; nothing else on the Mac
/// changes. Only a cable on the network the Mac's Wi-Fi is on counts: anywhere else the phone's
/// remembered address may be some other device (F-19).
public enum CableChoice {
    /// An active IPv4 network service (`State:/Network/Service/*/IPv4`).
    public struct Service: Equatable, Sendable {
        public let interface: String
        public let address: String
        public let router: String
        /// macOS's name for the network: the router's address with its hardware address.
        public let signature: String?

        public init(interface: String, address: String, router: String, signature: String?) {
            self.interface = interface
            self.address = address
            self.router = router
            self.signature = signature
        }
    }

    /// - Parameter primary: the interface macOS sends everything over (a VPN's while one is on).
    public static func pick(services: [Service], primary: String?, wifi: Set<String>) -> Service? {
        let wifiServices = services.filter { wifi.contains($0.interface) }
        let cables = services
            .filter { $0.interface.hasPrefix("en") && !wifi.contains($0.interface) }
            .sorted { $0.interface.localizedStandardCompare($1.interface) == .orderedAscending }
        // The Mac's own first choice, or its only network: Wi-Fi is off, or is an access point.
        if let first = cables.first(where: { $0.interface == primary }) { return first }
        guard !wifiServices.isEmpty else { return cables.first }
        return cables.first { cable in
            cable.signature != nil && wifiServices.contains { $0.signature == cable.signature && $0.router == cable.router }
        }
    }

    /// What the setting's row says.
    public static func subtitle(on: Bool, cable: String?, routeInterface: String?, connectedOverLan: Bool) -> String {
        guard on else {
            return "With Ethernet next to Wi-Fi, Conduit takes the cable. The rest of your Mac stays on Wi-Fi"
        }
        guard let cable else { return "No cable to your phone's network right now, so Conduit uses Wi-Fi" }
        guard connectedOverLan else { return "Cable found (\(cable)). Conduit uses it when it connects without USB" }
        return routeInterface == cable
            ? "Conduit runs over the cable (\(cable)). Without it, Wi-Fi takes over"
            : "Cable found (\(cable)). Conduit moves to it once the phone's windows and sound on this Mac are closed"
    }
}
