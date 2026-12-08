import Foundation

/// Signals that rotate a running patched scrcpy window (F-35, sender side). macOS keeps at most
/// one pending instance of a signal, so two identical signals sent back to back (a 180° turn)
/// can arrive as one. The steps are therefore spaced by `spacing`, and the turn is reduced to the
/// fewest quarter steps (270° clockwise is one counter-clockwise step).
public struct RuntimeRotationPlan: Equatable, Sendable {
    public enum Direction: Equatable, Sendable { case clockwise, counterClockwise }

    /// Gap between two signals, long enough for the client to take the first one.
    public static let spacing: Duration = .milliseconds(150)

    public let direction: Direction
    public let count: Int

    /// `nil` for no net rotation.
    public static func plan(clockwise steps: Int) -> RuntimeRotationPlan? {
        let quarter = ((steps % 4) + 4) % 4
        switch quarter {
        case 0: return nil
        case 3: return RuntimeRotationPlan(direction: .counterClockwise, count: 1)
        default: return RuntimeRotationPlan(direction: .clockwise, count: quarter)
        }
    }
}
