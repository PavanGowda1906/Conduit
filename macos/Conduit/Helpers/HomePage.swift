import Foundation

/// Which Home is on screen.
public enum HomePage: Equatable, Sendable {
    /// Whether a phone is paired isn't known yet.
    case loading
    /// No phone is paired: the guide.
    case guide
    /// The phone in use isn't connected.
    case away
    case connected

    /// A link that breaks off is mostly back at once: so long, in seconds, the page stays as it is.
    public static let patience = 4.0

    /// - Parameters:
    ///   - isPaired: nil while it isn't known yet.
    ///   - isStopped: nothing looks for the phone, mostly because the user disconnected it.
    ///   - lostFor: seconds since the link broke off; nil when there was none.
    public init(isPaired: Bool?, isConnected: Bool, isStopped: Bool, lostFor: TimeInterval?) {
        guard let isPaired else { self = .loading; return }
        guard isPaired else { self = .guide; return }
        let mayBeBack = !isStopped && (lostFor.map { $0 < Self.patience } ?? false)
        self = isConnected || mayBeBack ? .connected : .away
    }
}

/// What carries the link to the phone, in everyday words.
public enum LinkWay: Equatable, Sendable {
    case cable, wifi, ethernet, network

    /// `medium`: what carries a link over the network; nil over USB.
    public init(_ medium: LanEndpointHelpers.RouteMedium?) {
        switch medium {
        // USB tethering is a network inside the cable.
        case nil, .usbTether?: self = .cable
        case .wifi?: self = .wifi
        case .ethernet?: self = .ethernet
        case .unknown?: self = .network
        }
    }

    public var name: String {
        switch self {
        case .cable: return "Cable"
        case .wifi: return "Wi-Fi"
        case .ethernet: return "Ethernet"
        case .network: return "Network"
        }
    }

    public var icon: String {
        switch self {
        case .cable: return "usb"
        case .wifi: return "wifi"
        case .ethernet, .network: return "lan"
        }
    }

    public var connected: String {
        switch self {
        case .cable: return "Connected by cable"
        case .wifi, .ethernet: return "Connected over \(name)"
        case .network: return "Connected over the network"
        }
    }
}

/// The line under the phone's name.
public enum PhoneLine {
    public static func percent(_ level: Int) -> String { "\(level)%" }

    /// `Connected by cable · 82%, charging`
    public static func connected(_ way: LinkWay, battery: Int?, isCharging: Bool) -> String {
        guard let battery else { return way.connected }
        return "\(way.connected) · \(percent(battery))\(isCharging ? ", charging" : "")"
    }

    /// `Not connected · last seen 1 h ago`; without a time when none is known.
    public static func away(lastSeen: Date?, now: Date) -> String {
        "Not connected" + (lastSeen.map { " · last seen \(PhoneSwitching.ago(now.timeIntervalSince($0)))" } ?? "")
    }

    /// What the phone's panel adds: `3 ms · 31.2°C · Android 15`.
    public static func details(delay: UInt64?, temperature: String?, android: String?) -> String {
        [delay.map { "\($0) ms" }, temperature, android].compactMap { $0 }.joined(separator: " · ")
    }
}

/// The one card on Home while the phone is away: what Conduit does about it, and what the user can do.
public struct AwayCard: Equatable, Sendable {
    /// The connection mode.
    public enum Ways: Equatable, Sendable { case any, cableOnly, wifiOnly }

    public let title: String
    public let text: String
    /// What went wrong, when the text above doesn't say it already.
    public let problem: String?
    /// Conduit is trying right now.
    public let isSearching: Bool

    /// - Parameters:
    ///   - isHere: the phone was found, by cable or on this network.
    ///   - problem: the transport's own words.
    public init(name: String, step: HomeStep, trouble: HomeStep.Trouble, ways: Ways, isHere: Bool, isStopped: Bool, problem: String?) {
        switch trouble {
        case _ where step == .pairAgain:
            title = "\(name) doesn't know this Mac any more"
            text = "Plug in the cable and it pairs again by itself, or pair again with a code to scan."
            self.problem = nil
            isSearching = false
        case .endsOnThePhone:
            title = "\(name) has paused the connection"
            text = problem ?? "Open Conduit on the phone to go on."
            self.problem = nil
            isSearching = false
        case .blockedByMacos:
            title = "macOS keeps Conduit off the network"
            text = problem ?? "Allow Conduit in System Settings › Privacy & Security › Local Network."
            self.problem = nil
            isSearching = false
        case .none, .notThere, .keyRefused, .other:
            title = isStopped ? "\(name) is disconnected" : isHere ? "Connecting to \(name)…" : "Looking for \(name)…"
            text = isStopped ? "Click Connect to use it again\(ways == .wifiOnly ? "." : ", or plug in the cable.")"
                : isHere ? "It is here and connects by itself in a moment. If it doesn't, open Conduit on the phone." : Self.wayBack(ways)
            // That it doesn't answer is what "Looking for" says.
            self.problem = trouble == .notThere && !isStopped ? nil : problem
            isSearching = !isStopped
        }
    }

    private static func wayBack(_ ways: Ways) -> String {
        switch ways {
        case .any: return "Plug in the cable, or bring the phone onto the same Wi-Fi with Conduit open. It connects by itself."
        case .cableOnly: return "Settings allow the cable only. Plug it in, and the phone connects by itself."
        case .wifiOnly: return "Settings allow Wi-Fi only. Bring the phone onto the same Wi-Fi with Conduit open. It connects by itself."
        }
    }
}
