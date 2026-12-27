import Foundation

/// The phone asks for its mirror, PC Mode or camera to be open or closed on this Mac: whether that means
/// pressing the button here. It names the state it wants, so the same request twice changes nothing.
public final class PhoneSurfaceAsk<Surface: Hashable> {
    /// A window that is only just opening may not count as running yet: a second tap must not press again.
    static var pause: TimeInterval { 1 }

    private var last: [Surface: Date] = [:]

    public init() {}

    public func presses(_ surface: Surface, on: Bool, running: Bool, can: Bool, now: Date) -> Bool {
        guard on != running, !on || can else { return false }
        if let before = last[surface], now.timeIntervalSince(before) < Self.pause, now >= before { return false }
        last[surface] = now
        return true
    }
}
