import Foundation

// The phone switcher's rules (port of the Linux app's `ui/phones.rs` and `session.rs::offer`): what each
// phone's line says, which one is number n, and which one to offer when the one in use is gone. No I/O.

/// The link to the phone in use, as far as these rules need it.
public enum PhoneLink: Equatable, Sendable {
    /// `badge`: route and delay (`USB · 3 ms`).
    case active(badge: String?)
    /// Nothing is running: never started, or the user disconnected.
    case stopped
    /// `problem`: why it does not work, in a few words.
    case trying(problem: String?, hadSession: Bool)
}

/// One paired phone as the lists show it.
public struct PhoneEntry: Equatable, Identifiable, Sendable {
    public let peerId: String
    public let name: String
    /// The phone's own name, when the user gave it another one.
    public var ownName: String?
    public var isInUse: Bool
    /// It announces itself on this network right now.
    public var isNearby: Bool
    public var isOnCable: Bool
    public var lastSeen: Date?

    public var id: String { peerId }
    public var isHere: Bool { isNearby || isOnCable }

    public init(peerId: String, name: String, ownName: String? = nil, isInUse: Bool = false, isNearby: Bool = false,
                isOnCable: Bool = false, lastSeen: Date? = nil) {
        self.peerId = peerId
        self.name = name
        self.ownName = ownName
        self.isInUse = isInUse
        self.isNearby = isNearby
        self.isOnCable = isOnCable
        self.lastSeen = lastSeen
    }
}

public enum PhoneSwitching {
    /// How long the phone in use may be away before another one is offered.
    public static let offerAfter: TimeInterval = 8

    public static func entries(_ roster: PhoneRoster, inUse: String?, nearby: Set<String>, cable: UsbCableState) -> [PhoneEntry] {
        let labels = roster.labels
        var plugged: String?
        switch roster.owner(of: cable) {
        case .inUse: plugged = inUse
        case .stored(let peerId): plugged = peerId
        case .stranger, .undecided: break
        }
        return roster.phones.map {
            PhoneEntry(peerId: $0.peerId, name: labels[$0.peerId] ?? $0.displayName, ownName: $0.nickname == nil ? nil : $0.name,
                       isInUse: $0.peerId == inUse, isNearby: nearby.contains($0.peerId), isOnCable: $0.peerId == plugged,
                       lastSeen: $0.lastSeen)
        }
    }

    /// What a phone is doing: only what is known.
    public static func line(_ phone: PhoneEntry, link: PhoneLink, rejected: Bool = false, now: Date) -> String {
        guard phone.isInUse else {
            if phone.isOnCable { return "On the USB cable" }
            if phone.isNearby { return "Nearby" }
            return phone.lastSeen.map { "Last seen \(ago(now.timeIntervalSince($0)))" } ?? "Not nearby"
        }
        switch link {
        case .active(let badge): return badge.map { "Connected · \($0)" } ?? "Connected"
        case .stopped: return "Not connected"
        case .trying(let problem, let hadSession):
            if rejected { return "Needs pairing again" }
            if let problem { return problem }
            if hadSession { return "Reconnecting…" }
            return phone.isHere ? "Connecting…" : "Looking for it…"
        }
    }

    /// `just now`, `5 min ago`, `3 h ago`, `1 day ago`, `12 days ago`.
    public static func ago(_ seconds: TimeInterval) -> String {
        let min = Int(max(seconds, 0) / 60)
        switch min {
        case 0: return "just now"
        case 1..<60: return "\(min) min ago"
        case 60..<1440: return "\(min / 60) h ago"
        case 1440..<2880: return "1 day ago"
        default: return "\(min / 1440) days ago"
        }
    }

    /// The other phones for a menu: `Work · Nearby`. Without a time: a menu is not redrawn every minute.
    public static func menuTitle(_ phone: PhoneEntry) -> String {
        phone.name + (phone.isOnCable ? " · On the USB cable" : phone.isNearby ? " · Nearby" : "")
    }

    public enum Pick: Equatable, Sendable {
        case phone(String)
        case alreadyInUse
        case none(String)
    }

    /// The `n`th phone of the list, from 1.
    public static func nth(_ n: Int, of phones: [PhoneEntry]) -> Pick {
        guard phones.indices.contains(n - 1) else {
            switch phones.count {
            case 0: return .none("No phone is paired yet")
            case 1: return .none("There is no phone \(n): only one is paired")
            default: return .none("There is no phone \(n): \(phones.count) are paired")
            }
        }
        return phones[n - 1].isInUse ? .alreadyInUse : .phone(phones[n - 1].peerId)
    }

    /// Which other phone to offer while the one in use is away: one on the cable, else the first one nearby.
    /// `isIdle`: nothing is being paired, unpaired or switched. `cable`, `wifi`: the ways the connection mode allows.
    public static func offer(_ phones: [PhoneEntry], link: PhoneLink, isIdle: Bool, cable: Bool = true, wifi: Bool = true) -> PhoneEntry? {
        // Disconnected by the user: that is a choice, not a phone that went away.
        guard isIdle, case .trying = link, let inUse = phones.first(where: \.isInUse) else { return nil }
        // A phone that is still here is about to reconnect, or says why it does not.
        guard !(cable && inUse.isOnCable), !(wifi && inUse.isNearby) else { return nil }
        let others = phones.filter { !$0.isInUse }
        return others.first { cable && $0.isOnCable } ?? others.first { wifi && $0.isNearby }
    }
}
