import Foundation

/// Follows one swipe on the trackpad. The direction is fixed by its first step (the Linux app's
/// `embed/touchpad.rs`). Three fingers belong to macOS, so on the Mac it is fed the two-finger scrolling
/// over the PC Mode taskbar.
public struct TrackpadSwipe: Sendable {
    public enum Direction: Equatable, Sendable { case up, down, left, right }

    public enum Step: Equatable, Sendable {
        /// The fingers went this far. Sideways it comes again for every further `step`, also back.
        case go(Direction)
        /// The fingers left the trackpad, or (`false`) macOS took the gesture over.
        case end(done: Bool)
    }

    /// Points to the first step, and between two sideways.
    static let first = 60.0
    static let step = 110.0

    private var isActive = false
    private var x = 0.0
    private var y = 0.0
    private var isSideways: Bool?

    public init() {}

    public mutating func begin() {
        self = TrackpadSwipe()
        isActive = true
    }

    /// Finger movement in points, y down.
    public mutating func update(dx: Double, dy: Double) -> Step? {
        // Up and down happen once.
        guard isActive, dx.isFinite, dy.isFinite, isSideways != false else { return nil }
        x += dx
        y += dy
        let isFirst = isSideways == nil
        if isFirst {
            guard hypot(x, y) >= Self.first else { return nil }
            // Diagonal: wait until it is clear.
            if abs(x) < 1.4 * abs(y) && abs(y) < 1.4 * abs(x) { return nil }
            isSideways = abs(x) > abs(y)
        }
        let sideways = isSideways == true
        let along = sideways ? x : y
        guard isFirst || abs(along) >= Self.step else { return nil }
        x = 0
        y = 0
        if sideways { return .go(along > 0 ? .right : .left) }
        return .go(along > 0 ? .down : .up)
    }

    /// `nil` when nothing had happened.
    public mutating func end(cancelled: Bool) -> Step? {
        let went = isSideways != nil
        self = TrackpadSwipe()
        return went ? .end(done: !cancelled) : nil
    }

    /// The way the fingers went (y down) behind a scroll event, whatever the scroll direction setting is.
    public static func fingers(dx: Double, dy: Double, natural: Bool) -> (Double, Double) {
        natural ? (dx, dy) : (-dx, -dy)
    }
}

/// What a swipe on the PC Mode taskbar does.
public enum TaskbarSwipe: Equatable, Sendable {
    case overview
    case desktop
    /// The switcher, held until the fingers leave.
    case switchWindows(forward: Bool)

    public init(_ direction: TrackpadSwipe.Direction) {
        switch direction {
        case .up: self = .overview
        case .down: self = .desktop
        case .left: self = .switchWindows(forward: false)
        case .right: self = .switchWindows(forward: true)
        }
    }
}
