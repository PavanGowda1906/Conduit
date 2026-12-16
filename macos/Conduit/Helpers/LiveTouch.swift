import Foundation

/// The one ordered queue of live input for the wireless mirror: pointer steps (`media.touch`),
/// wheel steps (`media.scroll`), keys, text and edits (`media.key` / `.text` / `.edit`).
///
/// The Mac sends one item at a time and awaits the phone's answer before the next, so the phone
/// sees everything in the order it happened (a click, then the text typed into that field).
/// While an item is in flight, new input merges into the tail where that is lossless: moves into
/// the trailing Move (up to `maxPoints`, thinned evenly beyond, never losing the newest point),
/// text into trailing text (up to `maxTextBytes`), wheel steps into a trailing wheel step.
/// Down, Up, Cancel, keys, edits and Back are never merged or dropped. Coordinates are normalized 0...1.
public struct PhoneInputQueue: Sendable {
    public enum Action: Equatable, Sendable { case down, move, up, cancel }

    public enum Edit: Equatable, Sendable { case selectAll, cut, copy, paste }

    public struct Point: Equatable, Sendable {
        public var x: Double
        public var y: Double
        /// Milliseconds since the previous point (0 for the first).
        public var dtMs: UInt16

        public init(x: Double, y: Double, dtMs: UInt16) {
            self.x = x
            self.y = y
            self.dtMs = dtMs
        }
    }

    public struct Step: Equatable, Sendable {
        public var action: Action
        public var points: [Point]
    }

    public enum Item: Equatable, Sendable {
        case touch(Step)
        case wheel(x: Double, y: Double, dx: Double, dy: Double)
        case key(code: UInt16, meta: UInt32)
        case text(String)
        case edit(Edit)
        /// The phone's Back (Escape), in order with the typing before it.
        case back
    }

    /// Matches the protocol's `MAX_TOUCH_POINTS`.
    public static let maxPoints = 32
    /// Matches the protocol's `MAX_GESTURE_MS`.
    static let maxStepMs = 10_000
    /// Matches the protocol's `MAX_TEXT_INPUT_BYTES`.
    public static let maxTextBytes = 1024

    private var queue: [Item] = []
    private var lastTime: TimeInterval?
    public private(set) var isDown = false

    public init() {}

    public var isEmpty: Bool { queue.isEmpty }

    // MARK: Pointer

    public mutating func down(x: Double, y: Double, at time: TimeInterval) {
        if isDown { queue.append(.touch(Step(action: .cancel, points: []))) }
        isDown = true
        lastTime = time
        queue.append(.touch(Step(action: .down, points: [Point(x: clamp(x), y: clamp(y), dtMs: 0)])))
    }

    /// Ignored while no pointer is down.
    public mutating func move(x: Double, y: Double, at time: TimeInterval) {
        guard isDown else { return }
        let point = Point(x: clamp(x), y: clamp(y), dtMs: elapsed(to: time))
        if case .touch(var tail)? = queue.last, tail.action == .move {
            tail.points.append(point)
            if tail.points.count > Self.maxPoints { tail.points = Self.thinned(tail.points) }
            queue[queue.count - 1] = .touch(tail)
        } else {
            queue.append(.touch(Step(action: .move, points: [point])))
        }
    }

    /// Ignored while no pointer is down.
    public mutating func up(x: Double, y: Double, at time: TimeInterval) {
        guard isDown else { return }
        isDown = false
        queue.append(.touch(Step(action: .up, points: [Point(x: clamp(x), y: clamp(y), dtMs: elapsed(to: time))])))
        lastTime = nil
    }

    /// Lifts a held pointer where it is (window lost focus, stream ended).
    public mutating func cancel() {
        guard isDown else { return }
        isDown = false
        lastTime = nil
        queue.append(.touch(Step(action: .cancel, points: [])))
    }

    // MARK: Wheel, keys, text

    /// A wheel step at (x, y) moving content by (dx, dy) of the screen; merged into a trailing one.
    public mutating func wheel(x: Double, y: Double, dx: Double, dy: Double) {
        guard dx.isFinite, dy.isFinite else { return }
        if case .wheel(_, _, let pdx, let pdy)? = queue.last {
            queue[queue.count - 1] = .wheel(x: clamp(x), y: clamp(y), dx: Self.unit(pdx + dx), dy: Self.unit(pdy + dy))
        } else {
            queue.append(.wheel(x: clamp(x), y: clamp(y), dx: Self.unit(dx), dy: Self.unit(dy)))
        }
    }

    public mutating func key(code: UInt16, meta: UInt32) {
        queue.append(.key(code: code, meta: meta))
    }

    public mutating func edit(_ e: Edit) {
        queue.append(.edit(e))
    }

    public mutating func back() {
        queue.append(.back)
    }

    /// Typed or pasted text, split on character boundaries into `maxTextBytes` pieces.
    public mutating func text(_ s: String) {
        for piece in Self.pieces(s) {
            if case .text(let tail)? = queue.last, tail.utf8.count + piece.utf8.count <= Self.maxTextBytes {
                queue[queue.count - 1] = .text(tail + piece)
            } else {
                queue.append(.text(piece))
            }
        }
    }

    // MARK: Draining

    /// The next item to send, oldest first.
    public mutating func next() -> Item? {
        queue.isEmpty ? nil : queue.removeFirst()
    }

    /// Drops everything queued (the stream ended or the session went away).
    public mutating func reset() {
        queue.removeAll()
        isDown = false
        lastTime = nil
    }

    private mutating func elapsed(to time: TimeInterval) -> UInt16 {
        defer { lastTime = time }
        guard let last = lastTime else { return 0 }
        let ms = ((time - last) * 1000).rounded()
        return UInt16(clamping: Int(min(max(ms, 0), Double(Self.maxStepMs))))
    }

    /// Halves a run of points, keeping the last one and adding up the time of the dropped ones.
    static func thinned(_ points: [Point]) -> [Point] {
        var out: [Point] = []
        out.reserveCapacity(points.count / 2 + 1)
        var carried = 0
        for (i, p) in points.enumerated() {
            let keep = i % 2 == 1 || i == points.count - 1
            if keep {
                var q = p
                q.dtMs = UInt16(clamping: min(Int(p.dtMs) + carried, maxStepMs))
                out.append(q)
                carried = 0
            } else {
                carried += Int(p.dtMs)
            }
        }
        return out
    }

    /// Splits text into pieces of at most `maxTextBytes` UTF-8 bytes without cutting a character.
    static func pieces(_ s: String) -> [String] {
        guard !s.isEmpty else { return [] }
        var out: [String] = []
        var current = ""
        var bytes = 0
        for ch in s {
            let n = String(ch).utf8.count
            guard n <= maxTextBytes else { continue }
            if bytes + n > maxTextBytes {
                out.append(current)
                current = ""
                bytes = 0
            }
            current.append(ch)
            bytes += n
        }
        if !current.isEmpty { out.append(current) }
        return out
    }

    private static func unit(_ v: Double) -> Double { min(max(v, -1), 1) }

    private func clamp(_ v: Double) -> Double {
        v.isFinite ? min(max(v, 0), 1) : 0
    }
}

/// Turns a trackpad (or Magic Mouse) two-finger scroll into a touch drag on the phone, so the
/// phone scrolls under the fingers and flings on its own when they lift. Normalized 0...1.
///
/// - Nothing is sent until the fingers moved more than `startThreshold`: a resting touch must
///   never become a tap on the phone.
/// - The finger starts inside `inset` of every edge, so a scroll never begins as a Back or
///   Home edge gesture; one that would leave the screen lifts and starts over from there.
/// - Momentum events are the Mac's own inertia: the phone makes its own, so they are ignored by
///   the caller.
public struct ScrollDragMapper: Sendable {
    public enum Output: Equatable, Sendable {
        case down(Double, Double)
        case move(Double, Double)
        case up(Double, Double)
    }

    public var startThreshold = 0.015
    public var inset = 0.12

    private var start: (x: Double, y: Double)?
    private var pending = (x: 0.0, y: 0.0)
    private var finger: (x: Double, y: Double)?

    public init() {}

    public var isDragging: Bool { finger != nil }

    /// The fingers touched down over the mirror at (x, y). Lifts a drag still held from a
    /// gesture that never ended.
    public mutating func began(x: Double, y: Double) -> [Output] {
        let out = ended()
        start = (safe(x), safe(y))
        return out
    }

    /// The fingers moved the content by (dx, dy) of the screen.
    public mutating func changed(dx: Double, dy: Double) -> [Output] {
        guard let origin = start else { return [] }
        guard let at = finger else {
            pending.x += dx
            pending.y += dy
            guard hypot(pending.x, pending.y) > startThreshold else { return [] }
            let to = clampInside((origin.x + pending.x, origin.y + pending.y))
            finger = to
            return [.down(origin.x, origin.y), .move(to.x, to.y)]
        }
        let to = (at.x + dx, at.y + dy)
        if to.0 < 0 || to.0 > 1 || to.1 < 0 || to.1 > 1 {
            // About to leave the screen: lift here and continue from the start point.
            let restart = clampInside((origin.x + dx, origin.y + dy))
            finger = restart
            return [.up(at.x, at.y), .down(origin.x, origin.y), .move(restart.x, restart.y)]
        }
        finger = to
        return [.move(to.0, to.1)]
    }

    /// The fingers lifted (or the gesture was cancelled).
    public mutating func ended() -> [Output] {
        defer {
            start = nil
            finger = nil
            pending = (0, 0)
        }
        guard let at = finger else { return [] }
        return [.up(at.x, at.y)]
    }

    private func safe(_ v: Double) -> Double {
        min(max(v.isFinite ? v : 0.5, inset), 1 - inset)
    }

    private func clampInside(_ p: (Double, Double)) -> (x: Double, y: Double) {
        (min(max(p.0, 0), 1), min(max(p.1, 0), 1))
    }
}
