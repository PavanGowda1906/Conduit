import Foundation

/// "This phone's screen is broken", said by the user for each phone: the picture on this Mac is the only one it has.
/// (`mirror/broken.rs` says the same on Linux.)
public enum BrokenScreen {
    public static let title = "This phone's screen is broken"
    public static let whenOff = "Cracked, dark or without touch? Then Mirror opens by itself every time this phone connects."

    /// `staysAllowed`: `StaysAllowed.isOn`; nil: nothing to switch on this phone.
    public static func whenOn(staysAllowed: Bool?) -> String {
        "Mirror opens by itself every time this phone connects. Where Conduit says \u{201C}on the phone\u{201D}, do it in that window."
            + (staysAllowed == false ? " Also switch on \(StaysAllowed.title): otherwise the phone may ask on its broken screen one day." : "")
    }

    /// For a page that Android keeps off every computer.
    public static let hiddenDetail = "Its picture stays black here, as the app wants it, and Android lets no computer show it. "
        + "Clicks and typing still arrive."
}

/// When Mirror opens by itself for such a phone: once each time the phone comes, and again when the connection closed it.
/// One that the user closed stays closed.
public struct MirrorForBrokenScreen: Equatable, Sendable {
    /// Gone for that long, the phone has come anew. Changing from the cable to Wi-Fi takes less.
    public static let away: TimeInterval = 20
    /// A dropped connection needs a moment before it can carry a picture again.
    public static let pause: TimeInterval = 3
    /// So often in a row, then no more until the phone comes anew.
    public static let tries = 3
    /// A picture that was there for that long did work: counting starts again.
    static let worked: TimeInterval = 30

    private var phone: String?
    private var isDone = false
    private var goneSince: Date?
    private var notBefore: Date?
    private var drops = 0
    private var openedAt: Date?

    public init() {}

    /// To be asked after every change. `phone`: the one in use, if its screen is broken. `isIdle`: nothing of the phone is
    /// on this Mac's screen or on its way there. `isPrivate`: Privacy Blur is on, so nobody wants a picture popping up.
    public mutating func shouldOpen(phone: String?, isIdle: Bool, isPrivate: Bool, scrcpyReachesPhone: Bool, now: Date) -> Bool {
        guard let phone else {
            self = Self()
            return false
        }
        guard scrcpyReachesPhone else {
            goneSince = goneSince ?? now
            return false
        }
        if phone != self.phone || goneSince.map({ now.timeIntervalSince($0) >= Self.away }) ?? false {
            self = Self()
            self.phone = phone
        }
        goneSince = nil
        guard !isDone else { return false }
        if let notBefore, now < notBefore { return false }
        isDone = true
        guard isIdle, !isPrivate else { return false }
        openedAt = now
        return true
    }

    /// Mirror ended without the user or Conduit ending it. After how long to ask again; nil: not any more.
    public mutating func dropped(now: Date) -> TimeInterval? {
        guard phone != nil else { return nil }
        if openedAt.map({ now.timeIntervalSince($0) >= Self.worked }) ?? true { drops = 0 }
        guard drops < Self.tries else { return nil }
        drops += 1
        isDone = false
        notBefore = now.addingTimeInterval(Self.pause)
        return Self.pause
    }
}
