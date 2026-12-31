import Foundation

/// What the app that plays on the phone offers right now. What it does not offer is off, 0 or empty.
public struct PlayerState: Equatable, Sendable {
    public enum RatingKind: Sendable { case none, heart, thumbs }
    public enum Rating: Sendable { case none, up, down }

    /// A button the app adds itself (like, shuffle, repeat, ...).
    public struct Button: Hashable, Identifiable, Sendable {
        public let id: String
        public let label: String
        /// The phone's number for its icon; 0 without one.
        public let icon: UInt32

        public init(id: String, label: String, icon: UInt32) {
            self.id = id
            self.label = label
            self.icon = icon
        }
    }

    public var package: String
    /// When `positionMs` was true.
    public var receivedAt: Date
    public var isAdvancing = false
    public var positionMs: Int64 = 0
    /// Zero or less when unknown, as for a live stream.
    public var durationMs: Int64 = -1
    public var speed = 1.0
    public var canSeek = false
    public var canSetSpeed = false
    public var ratingKind = RatingKind.none
    public var rating = Rating.none
    public var volume = 0
    /// 0 when the volume cannot be set from here.
    public var volumeMax = 0
    public var buttons: [Button] = []

    public init(package: String, receivedAt: Date) {
        self.package = package
        self.receivedAt = receivedAt
    }

    /// The phone reports the position on a change only; in between it is worked out here.
    public func position(at date: Date) -> Int64 {
        var ms = positionMs
        if isAdvancing { ms += Int64(max(date.timeIntervalSince(receivedAt), 0) * 1000 * speed) }
        return max(durationMs > 0 ? min(ms, durationMs) : ms, 0)
    }

    /// When the shown second changes next; nil while the position stands still.
    public func nextSecond(after date: Date) -> Date? {
        guard isAdvancing, speed > 0, durationMs <= 0 || position(at: date) < durationMs else { return nil }
        let into = Double(position(at: date) % 1000) / 1000
        // A little late rather than a moment too early, when the second has not changed yet.
        return max(date, receivedAt) + (1 - into) / speed + 0.01
    }

    /// Where a skip of some seconds lands. Forward stops a second before the end, so that a skip
    /// never jumps to the next track by surprise.
    public func skipTarget(by seconds: Int64, at date: Date) -> Int64 {
        let now = position(at: date)
        let target = max(now + seconds * 1000, 0)
        return durationMs > 0 && seconds > 0 ? max(min(target, durationMs - 1000), now) : target
    }
}

/// A progress that goes on evenly by itself until it is full.
public struct ProgressRun: Equatable, Sendable {
    /// 0...1 at `since`.
    public var value: Double
    public var perSecond: Double
    public var since: Date

    public init(value: Double, perSecond: Double = 0, since: Date = .distantPast) {
        self.value = value
        self.perSecond = perSecond
        self.since = since
    }

    public func value(at date: Date) -> Double {
        let gone = perSecond > 0 ? max(date.timeIntervalSince(since), 0) * perSecond : 0
        return min(max(value + gone, 0), 1)
    }

    /// Seconds until it is full; nil while it stands still.
    public func secondsLeft(at date: Date) -> TimeInterval? {
        let now = value(at: date)
        return perSecond > 0 && now < 1 ? (1 - now) / perSecond : nil
    }
}

extension PlayerState {
    /// Nil without a known length.
    public var progress: ProgressRun? {
        guard durationMs > 0 else { return nil }
        let length = Double(durationMs)
        return ProgressRun(value: Double(positionMs) / length, perSecond: isAdvancing ? speed * 1000 / length : 0, since: receivedAt)
    }
}

public enum PlayerTime {
    /// 0:17, 4:21, 1:02:03.
    public static func text(_ ms: Int64) -> String {
        let s = max(ms, 0) / 1000
        let seconds = s % 60 < 10 ? "0\(s % 60)" : "\(s % 60)"
        guard s >= 3600 else { return "\(s / 60):\(seconds)" }
        let minutes = s / 60 % 60
        return "\(s / 3600):\(minutes < 10 ? "0" : "")\(minutes):\(seconds)"
    }
}

public enum PlayerSpeed {
    public static let choices = [0.5, 0.75, 1, 1.25, 1.5, 2]

    /// Nil at the end of the choices.
    public static func next(after speed: Double, faster: Bool) -> Double? {
        faster ? choices.first { $0 > speed + 0.01 } : choices.last { $0 < speed - 0.01 }
    }

    public static func label(_ speed: Double) -> String {
        let hundredths = Int((speed * 100).rounded())
        let whole = hundredths / 100, rest = hundredths % 100
        if rest == 0 { return "\(whole)×" }
        return rest % 10 == 0 ? "\(whole).\(rest / 10)×" : "\(whole).\(rest < 10 ? "0" : "")\(rest)×"
    }
}

/// A click shows at once. It stays when the phone reports the same, and is taken back when the phone
/// refuses it or the app ignores it.
public struct PlayerOptimism: Sendable {
    public enum Change: Equatable, Sendable {
        case seek(ms: Int64)
        case rate(PlayerState.Rating)
        case speed(Double)
        case volume(Int)

        fileprivate var kind: Int {
            switch self {
            case .seek: return 0
            case .rate: return 1
            case .speed: return 2
            case .volume: return 3
            }
        }
    }

    /// How long a click may wait for the phone to agree.
    public static let patience: TimeInterval = 2
    /// Apps settle on the nearest frame or chunk.
    private static let seekTolerance: Int64 = 2_500

    private struct Pending: Sendable {
        let id: Int
        let change: Change
        let at: Date
    }

    private var confirmed: PlayerState?
    private var pending: [Pending] = []
    private var lastID = 0

    public init() {}

    /// What to show now.
    public var shown: PlayerState? {
        guard var state = confirmed else { return nil }
        for p in pending { Self.apply(p, to: &state) }
        return state
    }

    /// When `expire` has something to take back.
    public var nextExpiry: Date? { pending.map(\.at).min().map { $0 + Self.patience } }

    /// Returns the click's id for `refused`; nil when nothing plays.
    public mutating func expect(_ change: Change, at date: Date) -> Int? {
        guard confirmed != nil else { return nil }
        lastID += 1
        pending.removeAll { $0.change.kind == change.kind }
        pending.append(Pending(id: lastID, change: change, at: date))
        return lastID
    }

    public mutating func receive(_ state: PlayerState?, at date: Date) {
        if state?.package != confirmed?.package { pending = [] }
        confirmed = state
        guard let state else { return }
        pending.removeAll { Self.agrees($0, state, at: date) }
        expire(at: date)
    }

    public mutating func refused(_ id: Int?) {
        pending.removeAll { $0.id == id }
    }

    public mutating func expire(at date: Date) {
        pending.removeAll { date >= $0.at + Self.patience }
    }

    /// A place in the old track means nothing in the new one.
    public mutating func trackChanged() {
        pending.removeAll { if case .volume = $0.change { return false } else { return true } }
    }

    private static func apply(_ p: Pending, to state: inout PlayerState) {
        switch p.change {
        case .seek(let ms):
            state.positionMs = ms
            state.receivedAt = p.at
        case .rate(let rating):
            state.rating = rating
        case .speed(let speed):
            // Up to the click the old speed counted.
            if state.receivedAt < p.at {
                state.positionMs = state.position(at: p.at)
                state.receivedAt = p.at
            }
            state.speed = speed
        case .volume(let level):
            state.volume = level
        }
    }

    private static func agrees(_ p: Pending, _ state: PlayerState, at date: Date) -> Bool {
        switch p.change {
        case .seek:
            var expected = state
            apply(p, to: &expected)
            return abs(expected.position(at: date) - state.position(at: date)) <= seekTolerance
        case .rate(let rating): return state.rating == rating
        case .speed(let speed): return abs(state.speed - speed) < 0.01
        case .volume(let level): return state.volume == level
        }
    }
}

/// Which button goes where on the Now Playing card. Previous, play and next are always there.
public struct PlayerSlots: Equatable, Sendable {
    public enum Item: Hashable, Identifiable, Sendable {
        case back, forward, speed
        case heart, thumbUp, thumbDown
        case own(PlayerState.Button)

        /// Stays the same when the app gives its button a new label and icon (repeat off, repeat all),
        /// so the button keeps the keyboard focus.
        public var id: String {
            if case .own(let button) = self { return "own:\(button.id)" }
            return "\(self)"
        }
    }

    /// Beside previous and next on the tall card, as on the phone's own card.
    public let left: Item?
    public let right: Item?
    /// The wide card's second group, or the tall card's second line.
    public let row: [Item]
    /// What the tall card has no room for.
    public let menu: [Item]

    /// How many the narrowest tall card holds in one line.
    public static let tallRowCapacity = 6

    public init(left: Item?, right: Item?, row: [Item], menu: [Item]) {
        self.left = left
        self.right = right
        self.row = row
        self.menu = menu
    }

    public init(state: PlayerState?, isTall: Bool) {
        guard let state else {
            self.init(left: nil, right: nil, row: [], menu: [])
            return
        }
        let skips: [Item] = state.canSeek ? [.back, .forward] : []
        let speed: [Item] = state.canSetSpeed ? [.speed] : []
        // An app with buttons of its own has like among them if it wants one, and the phone's card shows
        // no other. Ours beside them would be a second pair.
        let own: [Item]
        if !state.buttons.isEmpty {
            own = state.buttons.map { .own($0) }
        } else {
            switch state.ratingKind {
            case .none: own = []
            case .heart: own = [.heart]
            case .thumbs: own = [.thumbUp, .thumbDown]
            }
        }
        guard isTall else {
            self.init(left: nil, right: nil, row: skips + own + speed, menu: [])
            return
        }
        // Always a pair, so play stays in the middle.
        let beside: [Item]
        var rest: [Item]
        if own.count >= 2 {
            beside = Array(own.prefix(2))
            rest = skips + speed + own.dropFirst(2)
        } else {
            beside = skips
            rest = own + speed
        }
        var menu: [Item] = []
        if rest.count > Self.tallRowCapacity {
            menu = Array(rest.dropFirst(Self.tallRowCapacity - 1))
            rest = Array(rest.prefix(Self.tallRowCapacity - 1))
        }
        self.init(left: beside.first, right: beside.dropFirst().first, row: rest, menu: menu)
    }
}

/// Known faults of players, so that a button never does something else than it says.
public enum PlayerQuirks {
    /// What to say instead of sending a click the app would get wrong; nil for every other button.
    /// SimpMusic 2.9.0 passes Repeat from outside to its inner player only: the song loops from then on
    /// while the app, and so its button, still says "off".
    public static func refusal(button id: String, package: String) -> String? {
        package == "com.maxrave.simpmusic" && id == "repeat" ? "SimpMusic only changes Repeat inside its own app" : nil
    }
}
