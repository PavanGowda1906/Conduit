import Foundation

// A lighter picture while the connection cannot keep up. Pure, no clock reads. The same rules and numbers as
// in the Linux app (`embed/adapt.rs`, `lighter` in `mirror/controller.rs`).

/// When a running picture should get lighter, and when the better one is worth another try.
///
/// The measure is how much later than the best ones pictures come. Every step opens the window again, so
/// down waits a few seconds, and up waits for a long good spell and, if it can, for a moment in which
/// nothing moves.
public struct LinkAdapt: Equatable, Sendable {
    public enum Step: Equatable, Sendable { case down, up }

    /// A person notices this much on top of the usual delay.
    static let lateMs = 150
    static let fineMs = 40
    /// Late seconds until a step down; a good second takes one back.
    static let seconds = 3
    /// A stream that just started gets this long to settle.
    static let settle: TimeInterval = 6
    static let upWait: TimeInterval = 60
    static let maxFailed = 4

    /// Steps taken down and not up again.
    private var steps = 0
    private var late = 0
    private var changed: TimeInterval?
    private var goodSince: TimeInterval?
    private var wentUp: TimeInterval?
    /// How often going up did not last.
    private var failed = 0

    public init() {}

    /// Once a second with how late pictures came; `nil`: none came, a still screen sends nothing.
    /// `lighter`: there is something lighter to go to.
    public mutating func tick(now: TimeInterval, lateMs: Int?, lighter: Bool) -> Step? {
        guard let changed else {
            self.changed = now
            return nil
        }
        if now - changed < Self.settle { return nil }
        if let lateMs, lateMs > Self.lateMs {
            late += 1
            goodSince = nil
            guard late >= Self.seconds, lighter else { return nil }
            if let up = wentUp, now - up < Self.upWait { failed = min(failed + 1, Self.maxFailed) }
            wentUp = nil
            steps += 1
            return change(now, .down)
        }
        late = max(min(late, Self.seconds) - 1, 0)
        if let lateMs, lateMs > Self.fineMs {
            goodSince = nil
            return nil
        }
        let since = goodSince ?? now
        goodSince = since
        let wait = Self.upWait * Double(1 << failed)
        // The new window shows less of a gap while nothing moves.
        if steps == 0 || now - since < wait || (lateMs != nil && now - since < wait * 3) { return nil }
        steps -= 1
        wentUp = now
        return change(now, .up)
    }

    /// A window is there: from now on it settles.
    public mutating func opened(at now: TimeInterval) {
        changed = now
        forget()
    }

    /// Nobody looked for a while: what was late or good before says nothing about now.
    public mutating func forget() {
        late = 0
        goodSince = nil
    }

    private mutating func change(_ now: TimeInterval, _ step: Step) -> Step {
        late = 0
        goodSince = nil
        changed = now
        return step
    }
}

/// Follows one Mirror over the Wi-Fi bridge, never above what the user chose.
public struct LinkFollower: Equatable, Sendable {
    public struct Change: Equatable, Sendable {
        public let step: LinkAdapt.Step
        public let options: ScrcpyScreenOptions
    }

    static let lightest = 2

    private var chosen: ScrcpyScreenOptions?
    private var level = 0
    private var adapt = LinkAdapt()

    public init() {}

    /// Once a second. `current`: what the running Mirror was asked for. When that is not what this one left
    /// it with, the user started it anew.
    public mutating func tick(now: TimeInterval, lateMs: Int?, current: ScrcpyScreenOptions) -> Change? {
        if chosen.map({ Self.samePicture(Self.lighter($0, level), current) }) != true {
            chosen = current
            level = 0
            adapt = LinkAdapt()
        }
        guard let chosen else { return nil }
        // A step that changes nothing, because the picture is small already, is skipped.
        let now0 = Self.lighter(chosen, level)
        func differs(_ level: Int) -> Bool { !Self.samePicture(Self.lighter(chosen, level), now0) }
        let down = level < Self.lightest ? (level + 1...Self.lightest).first(where: differs) : nil
        guard let step = adapt.tick(now: now, lateMs: lateMs, lighter: down != nil) else { return nil }
        guard let next = step == .down ? down : (0..<level).last(where: differs) else { return nil }
        level = next
        return Change(step: step, options: Self.with(pictureOf: Self.lighter(chosen, next), current))
    }

    public mutating func opened(at now: TimeInterval) { adapt.opened(at: now) }
    public mutating func forget() { adapt.forget() }

    /// 0 is what was chosen.
    static func lighter(_ options: ScrcpyScreenOptions, _ level: Int) -> ScrcpyScreenOptions {
        guard level > 0 else { return options }
        // From what the bridge makes of it, not from a choice it would lower anyway.
        guard case .screen(var o) = ScrcpyRouteTuning.apply(ScrcpyConfig(mode: .screen(options)), route: .bridge).mode else { return options }
        let (size, percent) = level == 1 ? (1920, 60) : (1280, 35)
        o.maxSize = min(o.maxSize ?? size, size)
        o.maxFPS = min(o.maxFPS ?? 60, 60)
        if let rate = o.bitRate { o.bitRate = min(max(rate / 100 * percent, 2_000_000), rate) }
        return o
    }

    private static func samePicture(_ a: ScrcpyScreenOptions, _ b: ScrcpyScreenOptions) -> Bool {
        a.maxSize == b.maxSize && a.maxFPS == b.maxFPS && a.bitRate == b.bitRate && a.codec == b.codec
    }

    /// `options` with the other's picture: everything else stays as it is now.
    private static func with(pictureOf o: ScrcpyScreenOptions, _ options: ScrcpyScreenOptions) -> ScrcpyScreenOptions {
        var out = options
        (out.maxSize, out.maxFPS, out.bitRate, out.codec) = (o.maxSize, o.maxFPS, o.bitRate, o.codec)
        return out
    }
}
