import Foundation

/// A phone number somebody typed, for a call that is started here.
public struct PhoneNumber: Equatable, Sendable {
    /// Digits, perhaps after a plus: safe in a command to the phone.
    public let dial: String
    /// As it was typed.
    public let shown: String

    /// Nil: this is no number to call. Codes with `*` and `#` are none: they can change something on the phone or cost money.
    public init?(_ text: String) {
        var shown = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if shown.lowercased().hasPrefix("tel:") { shown = String(shown.dropFirst(4)) }
        guard shown.count <= 40, !Self.isSomethingElse(shown) else { return nil }
        var rest = Substring(shown)
        let isAbroad = rest.hasPrefix("+")
        if isAbroad { rest = rest.dropFirst() }
        // `+49 (0)30 …`: the zero is only for calls inside the country.
        let bare = isAbroad ? rest.replacingOccurrences(of: "(0)", with: "") : String(rest)
        guard bare.unicodeScalars.allSatisfy({ ("0"..."9").contains($0) || " \u{a0}\u{202f}-\u{2010}\u{2011}\u{2013}./()".unicodeScalars.contains($0) }) else { return nil }
        let digits = bare.filter { ("0"..."9").contains($0) }
        guard (3...15).contains(digits.count) else { return nil }
        (dial, self.shown) = ((isAbroad ? "+" : "") + digits, shown)
    }

    /// Dates and network addresses are made of the same signs.
    private static func isSomethingElse(_ text: String) -> Bool {
        let parts = text.split(omittingEmptySubsequences: false) { "./-".contains($0) }.map(\.count)
        if parts.count == 4, text.filter({ $0 == "." }).count == 3, parts.allSatisfy({ (1...3).contains($0) }) { return true }
        guard parts.count == 3, (1...2).contains(parts[1]) else { return false }
        return (1...2).contains(parts[0]) && [2, 4].contains(parts[2]) || parts[0] == 4 && (1...2).contains(parts[2])
    }
}

/// The call that was started on this Mac: until it is up, and as long as it lasts. Memory only.
public struct OwnCall: Equatable, Sendable {
    /// How long the phone may take before something must be in the way there.
    public static let patience = 8.0
    /// Somebody may still answer the phone's question about the SIM card.
    public static let longPatience = 60.0

    public private(set) var number: PhoneNumber?
    /// From the phone's contacts, when it was picked there.
    public private(set) var name: String?
    public var who: String? { name ?? number?.shown }
    /// The phone has it.
    public private(set) var isUp = false
    /// It takes long. It may still come, and another try is allowed.
    public private(set) var isLate = false
    public var isStarting: Bool { number != nil && !isUp && !isLate }

    public init() {}

    public mutating func start(_ number: PhoneNumber, name: String? = nil) { (self.number, self.name, isUp, isLate) = (number, name, false, false) }

    /// What the phone says. `phase` nil: it says nothing right now, as while the connection blinks.
    public mutating func phone(_ phase: CallMenu.Phase?, isIncoming: Bool) {
        guard number != nil, let phase else { return }
        // Somebody else may call before the phone gets to it.
        if phase != .idle { isUp = isUp || !isIncoming } else if isUp { self = OwnCall() }
    }

    public mutating func late() { if isStarting { isLate = true } }

    /// It did not come.
    public mutating func giveUp() { if !isUp { self = OwnCall() } }

    // MARK: Words

    public static let title = "Call a number"
    public static let detail = "Your phone makes the call, with its own SIM card."
    public static let noWay = "For that the phone needs the cable, or Screen over Wi-Fi turned on"
    public static let inCall = "The phone is in a call already"
    public static let noPhone = "This device can't make phone calls"
    public static let slow = "The phone hasn't started the call. Have a look at it: it may be asking which SIM card to use. Emergency numbers have to be dialled on the phone."
    public static let refused = "The phone did not let this Mac start a call. Dial the number on the phone."
    /// Calls are not shown here, so nothing more will be said about it.
    public static let onPhone = "The call is on the phone now"
}
