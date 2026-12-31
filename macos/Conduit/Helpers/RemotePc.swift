import CoreGraphics
import Foundation

/// The phone controls this Mac: what its input means here. Pure; `RemotePcController` applies it.
///
/// The phone speaks PC: Linux key codes, Ctrl / Alt / Super. On a Mac Ctrl is ⌘ (so Ctrl+C copies), Alt is
/// ⌥ and Super is ⌃. A phone that knows it talks to a Mac only labels its keys differently.
///
/// Privacy: these types carry keystrokes. Never log or print one.
public enum RemotePcKeys {
    public struct Modifiers: OptionSet, Hashable, Sendable {
        public let rawValue: UInt8
        public init(rawValue: UInt8) { self.rawValue = rawValue }
        public static let command = Modifiers(rawValue: 1)
        public static let shift = Modifiers(rawValue: 2)
        public static let option = Modifiers(rawValue: 4)
        public static let control = Modifiers(rawValue: 8)
    }

    public enum Meaning: Equatable, Sendable {
        case chord(UInt16, Modifiers)
        case openTerminal
        case nothing
    }

    /// The wire's modifier bits (1 Ctrl, 2 Shift, 4 Alt, 8 Super).
    public static func modifiers(_ mods: UInt8) -> Modifiers { Modifiers(rawValue: mods & 15) }

    static func modifier(virtualKey: UInt16) -> Modifiers? {
        switch virtualKey {
        case 0x37, 0x36: .command
        case 0x38, 0x3C: .shift
        case 0x3A, 0x3D: .option
        case 0x3B, 0x3E: .control
        default: nil
        }
    }

    /// The modifier keys in the order they go down for a shortcut.
    static func keys(for m: Modifiers) -> [(code: UInt16, flag: Modifiers)] {
        let all: [(code: UInt16, flag: Modifiers)] = [(0x3B, .control), (0x3A, .option), (0x37, .command), (0x38, .shift)]
        return all.filter { m.contains($0.flag) }
    }

    /// What a tapped key means on a Mac: some shortcuts of a PC are others here.
    public static func meaning(code: UInt16, mods: UInt8) -> Meaning {
        let m = modifiers(mods)
        switch (code, m) {
        case (15, [.option]): return .chord(0x30, .command) // Alt+Tab
        case (15, [.option, .shift]): return .chord(0x30, [.command, .shift])
        case (62, [.option]): return .chord(0x0C, .command) // Alt+F4: ⌘Q
        case (20, [.command, .option]): return .openTerminal // Ctrl+Alt+T
        case (125, []), (126, []): return .chord(0x31, .command) // Super: Spotlight
        case (99, []): return .chord(0x14, [.command, .shift]) // PrtSc: ⌘⇧3
        default: return virtualKey(evdev: code).map { .chord($0, m) } ?? .nothing
        }
    }

    /// Linux evdev code to the Mac's virtual key (both name a place on the keyboard, not a letter).
    public static func virtualKey(evdev: UInt16) -> UInt16? { table[evdev] }

    private static let table: [UInt16: UInt16] = [
        1: 0x35, 2: 0x12, 3: 0x13, 4: 0x14, 5: 0x15, 6: 0x17, 7: 0x16, 8: 0x1A, 9: 0x1C, 10: 0x19, 11: 0x1D, 12: 0x1B, 13: 0x18,
        14: 0x33, 15: 0x30, 16: 0x0C, 17: 0x0D, 18: 0x0E, 19: 0x0F, 20: 0x11, 21: 0x10, 22: 0x20, 23: 0x22, 24: 0x1F, 25: 0x23,
        26: 0x21, 27: 0x1E, 28: 0x24, 29: 0x37, 30: 0x00, 31: 0x01, 32: 0x02, 33: 0x03, 34: 0x05, 35: 0x04, 36: 0x26, 37: 0x28,
        38: 0x25, 39: 0x29, 40: 0x27, 41: 0x32, 42: 0x38, 43: 0x2A, 44: 0x06, 45: 0x07, 46: 0x08, 47: 0x09, 48: 0x0B, 49: 0x2D,
        50: 0x2E, 51: 0x2B, 52: 0x2F, 53: 0x2C, 54: 0x3C, 55: 0x43, 56: 0x3A, 57: 0x31, 58: 0x39,
        59: 0x7A, 60: 0x78, 61: 0x63, 62: 0x76, 63: 0x60, 64: 0x61, 65: 0x62, 66: 0x64, 67: 0x65, 68: 0x6D, 87: 0x67, 88: 0x6F,
        71: 0x59, 72: 0x5B, 73: 0x5C, 74: 0x4E, 75: 0x56, 76: 0x57, 77: 0x58, 78: 0x45, 79: 0x53, 80: 0x54, 81: 0x55, 82: 0x52,
        83: 0x41, 96: 0x4C, 97: 0x36, 98: 0x4B, 100: 0x3D, 102: 0x73, 103: 0x7E, 104: 0x74, 105: 0x7B, 106: 0x7C, 107: 0x77,
        108: 0x7D, 109: 0x79, 111: 0x75, 125: 0x3B, 126: 0x3E,
    ]
}

/// Turns the phone's input into the events to post. Keeps what the phone holds down, so all of it can be let go.
public struct RemotePcPlanner: Sendable {
    public enum Button: Int, Hashable, Sendable { case left, right, middle }
    public enum Press: Sendable { case up, down, tap }
    public enum Media: Sendable { case playPause, next, previous, volumeUp, volumeDown, mute, stop }

    public enum Input: Sendable {
        case move(dx: Int, dy: Int)
        /// Fractions of the shared screen, 0...65535.
        case moveTo(x: UInt16, y: UInt16)
        case button(Button, Press)
        /// 1/120 of a wheel notch; +dy scrolls down.
        case scroll(dx: Int, dy: Int)
        case key(code: UInt16, press: Press, mods: UInt8)
        case text(String)
        case media(Media)
        case lock
    }

    public enum Motion: Sendable { case move, drag, down, up }

    public enum Output: Equatable, Sendable {
        case pointer(Motion, at: CGPoint, dx: Int, dy: Int, button: Button, clicks: Int)
        /// Points; +dy scrolls up, as the Mac counts.
        case scroll(dx: Int32, dy: Int32)
        case key(code: UInt16, down: Bool, flags: RemotePcKeys.Modifiers)
        case type(String)
        /// `NX_KEYTYPE_*`.
        case media(Int)
        case openTerminal
    }

    /// Points per wheel notch: content follows the finger about 2:1.
    private static let pointsPerNotch = 60
    /// The Mac's own default for a double-click, and how far the pointer may wander in between.
    private static let doubleClick = 0.5
    private static let sameSpot = 4.0
    /// This soon after the phone's last move the Mac may still report the place before it.
    private static let trustOwn = 0.4

    private var at = CGPoint.zero
    private var movedAt = -Double.infinity
    private var heldButtons: [Button] = []
    private var heldKeys: [UInt16] = []
    private var lastClick: (button: Button, at: CGPoint, time: Double, count: Int)?
    private var scrollRest = (x: 0, y: 0)

    public init() {}

    private var heldFlags: RemotePcKeys.Modifiers {
        heldKeys.reduce(into: []) { if let m = RemotePcKeys.modifier(virtualKey: $1) { $0.insert(m) } }
    }

    /// `pointer`: where the Mac says it is. `displays`: the screens in global points, the shared one first.
    public mutating func plan(_ inputs: [Input], pointer: CGPoint, displays: [CGRect], now: Double) -> [Output] {
        if now - movedAt > Self.trustOwn { at = pointer }
        var out: [Output] = []
        var waiting: (dx: Int, dy: Int)?
        func flush(_ p: inout Self) {
            if let w = waiting { p.move(by: w.dx, w.dy, displays, now, &out) }
            waiting = nil
        }
        for input in inputs {
            if case .move(let dx, let dy) = input {
                waiting = ((waiting?.dx ?? 0) + dx, (waiting?.dy ?? 0) + dy)
                continue
            }
            flush(&self)
            apply(input, displays, now, &out)
        }
        flush(&self)
        return out
    }

    /// Lets go of everything the phone holds: it stopped, was stopped, or its message was lost.
    public mutating func releaseAll(pointer: CGPoint, now: Double) -> [Output] {
        if now - movedAt > Self.trustOwn { at = pointer }
        var out: [Output] = []
        for b in heldButtons { press(b, .up, now, &out) }
        for code in heldKeys.reversed() { key(code, down: false, &out) }
        scrollRest = (0, 0)
        return out
    }

    private mutating func apply(_ input: Input, _ displays: [CGRect], _ now: Double, _ out: inout [Output]) {
        switch input {
        case .move: break
        case .moveTo(let x, let y):
            guard let d = displays.first else { return }
            let to = CGPoint(x: d.minX + d.width * CGFloat(x) / 65535, y: d.minY + d.height * CGFloat(y) / 65535)
            go(to: Self.keepOn([d], to, from: at), now, &out)
        case .button(let b, .tap):
            press(b, .down, now, &out)
            press(b, .up, now, &out)
        case .button(let b, let p): press(b, p, now, &out)
        case .scroll(let dx, let dy):
            scrollRest.x += dx * Self.pointsPerNotch
            scrollRest.y += dy * Self.pointsPerNotch
            let (px, py) = (scrollRest.x / 120, scrollRest.y / 120)
            scrollRest.x -= px * 120
            scrollRest.y -= py * 120
            if px != 0 || py != 0 { out.append(.scroll(dx: Int32(-px), dy: Int32(-py))) }
        case .key(let code, .tap, let mods):
            switch RemotePcKeys.meaning(code: code, mods: mods) {
            case .chord(let k, let m): chord(k, m, &out)
            case .openTerminal: out.append(.openTerminal)
            case .nothing: break
            }
        case .key(let code, let p, _):
            guard let k = RemotePcKeys.virtualKey(evdev: code) else { return }
            key(k, down: p == .down, &out)
        case .text(let text): type(text, &out)
        case .media(let m):
            switch m {
            case .playPause: out.append(.media(16))
            case .next: out.append(.media(17))
            case .previous: out.append(.media(18))
            case .volumeUp: out.append(.media(0))
            case .volumeDown: out.append(.media(1))
            case .mute: out.append(.media(7))
            case .stop: break
            }
        case .lock: chord(0x0C, [.control, .command], &out)
        }
    }

    private mutating func move(by dx: Int, _ dy: Int, _ displays: [CGRect], _ now: Double, _ out: inout [Output]) {
        go(to: Self.keepOn(displays, CGPoint(x: at.x + CGFloat(dx), y: at.y + CGFloat(dy)), from: at), now, &out)
    }

    private mutating func go(to p: CGPoint, _ now: Double, _ out: inout [Output]) {
        let (dx, dy) = (Int((p.x - at.x).rounded()), Int((p.y - at.y).rounded()))
        at = p
        movedAt = now
        if let b = heldButtons.first {
            out.append(.pointer(.drag, at: p, dx: dx, dy: dy, button: b, clicks: lastClick?.count ?? 1))
        } else {
            out.append(.pointer(.move, at: p, dx: dx, dy: dy, button: .left, clicks: 0))
        }
    }

    private mutating func press(_ b: Button, _ p: Press, _ now: Double, _ out: inout [Output]) {
        if p == .down {
            guard !heldButtons.contains(b) else { return }
            heldButtons.append(b)
            var count = 1
            if let l = lastClick, l.button == b, now - l.time <= Self.doubleClick,
               abs(l.at.x - at.x) <= Self.sameSpot, abs(l.at.y - at.y) <= Self.sameSpot { count = l.count + 1 }
            lastClick = (b, at, now, count)
        } else {
            guard let i = heldButtons.firstIndex(of: b) else { return }
            heldButtons.remove(at: i)
        }
        movedAt = now
        let clicks = lastClick?.button == b ? lastClick?.count ?? 1 : 1
        out.append(.pointer(p == .down ? .down : .up, at: at, dx: 0, dy: 0, button: b, clicks: clicks))
    }

    private mutating func key(_ k: UInt16, down: Bool, _ out: inout [Output]) {
        if down {
            guard !heldKeys.contains(k) else { return }
            heldKeys.append(k)
        } else {
            guard let i = heldKeys.firstIndex(of: k) else { return }
            heldKeys.remove(at: i)
        }
        out.append(.key(code: k, down: down, flags: heldFlags))
    }

    private mutating func chord(_ k: UInt16, _ m: RemotePcKeys.Modifiers, _ out: inout [Output]) {
        var flags = heldFlags
        let extra = RemotePcKeys.keys(for: m.subtracting(flags))
        for e in extra {
            flags.insert(e.flag)
            out.append(.key(code: e.code, down: true, flags: flags))
        }
        out.append(.key(code: k, down: true, flags: flags))
        out.append(.key(code: k, down: false, flags: flags))
        for e in extra.reversed() {
            flags.remove(e.flag)
            out.append(.key(code: e.code, down: false, flags: flags))
        }
    }

    private func type(_ text: String, _ out: inout [Output]) {
        var run = ""
        func flush() {
            out += Self.pieces(of: run).map(Output.type)
            run = ""
        }
        for c in text {
            guard c == "\n" || c == "\t" else { run.append(c); continue }
            flush()
            let k: UInt16 = c == "\n" ? 0x24 : 0x30
            out += [.key(code: k, down: true, flags: []), .key(code: k, down: false, flags: [])]
        }
        flush()
    }

    /// One keyboard event carries at most 20 UTF-16 units; characters stay whole (one longer than that is alone).
    public static func pieces(of text: String) -> [String] {
        var out: [String] = []
        for c in text {
            if let last = out.last, last.utf16.count + String(c).utf16.count <= 20 { out[out.count - 1].append(c) } else { out.append(String(c)) }
        }
        return out
    }

    /// `p` if it is on a screen, else the nearest point of the screen `from` is on.
    public static func keepOn(_ displays: [CGRect], _ p: CGPoint, from: CGPoint) -> CGPoint {
        guard !displays.contains(where: { $0.contains(p) }),
              let d = displays.first(where: { $0.contains(from) }) ?? displays.first else { return p }
        return CGPoint(x: min(max(p.x, d.minX), d.maxX - 1), y: min(max(p.y, d.minY), d.maxY - 1))
    }
}

/// What the phone is told about this Mac (`remotepc.status`).
public struct RemotePcStatus: Equatable, Sendable {
    public var enabled = false
    public var controlling = false
    /// `conduit_protocol::remote_pc::caps`.
    public var caps: UInt16 = 0
    public var backend = ""
    public var detail = ""

    public static func build(allowed: Bool, controlling: Bool, canControl: Bool, canShow: Bool) -> RemotePcStatus {
        guard allowed else {
            return RemotePcStatus(detail: "Remote control is off. On the Mac, open Conduit's Settings and turn on \"Let this phone control this Mac\".")
        }
        var s = RemotePcStatus(enabled: true, controlling: controlling, caps: 128, backend: "macOS")
        if canControl { s.caps |= 1 | 2 | 4 | 32 | 64 }
        if canShow { s.caps |= 16 }
        if canControl && canShow { s.caps |= 8 }
        switch (canControl, canShow) {
        case (true, true): break
        case (true, false): s.detail = "To see the screen here, allow Conduit under Screen Recording in the Mac's Privacy settings."
        case (false, true): s.detail = "To move the pointer and type, allow Conduit under Accessibility in the Mac's Privacy settings."
        case (false, false): s.detail = "On the Mac, allow Conduit under Accessibility and Screen Recording in the Privacy settings."
        }
        return s
    }
}

public enum RemotePcPicture {
    public struct Size: Equatable, Sendable {
        public let width: Int
        public let height: Int
        public init(width: Int, height: Int) {
            self.width = width
            self.height = height
        }
    }

    /// The screen's pixels scaled so the longer edge is at most `maxEdge`; never enlarged. Even numbers.
    public static func size(width: Int, height: Int, maxEdge: Int) -> Size? {
        guard width > 1, height > 1, maxEdge > 1 else { return nil }
        let scale = min(1, Double(maxEdge) / Double(max(width, height)))
        func even(_ v: Int) -> Int { max(2, Int((Double(v) * scale / 2).rounded()) * 2) }
        return Size(width: even(width), height: even(height))
    }
}

/// The phones (peer ids) a switch is on for: those that may control this Mac, those with a broken screen. None unless the
/// user said so.
public struct ChosenPhones: Equatable, Sendable {
    public private(set) var peers: [String]
    public init(_ peers: [String]) { self.peers = peers }

    public func contains(_ peer: String?) -> Bool { peer.map(peers.contains) ?? false }

    public func setting(_ peer: String, _ on: Bool) -> ChosenPhones {
        ChosenPhones(peers.filter { $0 != peer } + (on ? [peer] : []))
    }

    public func keeping(_ paired: [String]) -> ChosenPhones { ChosenPhones(peers.filter(paired.contains)) }

    /// `old` was paired again and is `new` now.
    public func moving(_ old: String, to new: String) -> ChosenPhones {
        contains(old) ? setting(old, false).setting(new, true) : self
    }
}
