import AppKit
import ConduitHelpers

/// Posts the phone's input on this Mac, in order, on its own queue. Applies nothing while closed.
/// Privacy: keystrokes pass through here. Never log an input or an output.
final class RemotePcApplier: @unchecked Sendable {
    private let queue = DispatchQueue(label: "com.conduit.mac.remote-pc", qos: .userInteractive)
    private let lock = NSLock()
    private var open = false
    /// On `queue` only.
    private var planner = RemotePcPlanner()
    /// On `queue` only. Its own state: modifiers held on the Mac's keyboard do not mix in.
    private let source: CGEventSource? = {
        let s = CGEventSource(stateID: .privateState)
        // Otherwise the Mac's own mouse and keyboard pause after every posted event.
        s?.localEventsSuppressionInterval = 0
        return s
    }()

    private var isOpen: Bool { lock.withLock { open } }

    func setOpen(_ on: Bool) {
        lock.withLock { open = on }
        if !on { letGo() }
    }

    /// False while closed: nothing was applied.
    func apply(_ inputs: [RemotePcPlanner.Input]) -> Bool {
        guard isOpen else { return false }
        queue.async { [self] in
            guard isOpen else { return }
            post(planner.plan(inputs, pointer: Self.pointer, displays: Self.displays(), now: Self.now))
        }
        return true
    }

    /// Releases what the phone holds down.
    func letGo() {
        queue.async { [self] in post(planner.releaseAll(pointer: Self.pointer, now: Self.now)) }
    }

    /// App termination.
    func shutdown() {
        lock.withLock { open = false }
        queue.sync { post(planner.releaseAll(pointer: Self.pointer, now: Self.now)) }
    }

    // MARK: On `queue`

    private static var now: Double { ProcessInfo.processInfo.systemUptime }
    private static var pointer: CGPoint { CGEvent(source: nil)?.location ?? .zero }

    /// The main screen, the one that is shared, first.
    private static func displays() -> [CGRect] {
        var ids = [CGDirectDisplayID](repeating: 0, count: 16)
        var count: UInt32 = 0
        guard CGGetActiveDisplayList(16, &ids, &count) == .success else { return [] }
        let main = CGMainDisplayID()
        return ([main] + ids.prefix(Int(count)).filter { $0 != main }).map(CGDisplayBounds)
    }

    private func post(_ outputs: [RemotePcPlanner.Output]) {
        for o in outputs {
            switch o {
            case .pointer(let motion, let at, let dx, let dy, let button, let clicks):
                pointer(motion, at, dx, dy, button, clicks)
            case .scroll(let dx, let dy):
                CGEvent(scrollWheelEvent2Source: source, units: .pixel, wheelCount: 2, wheel1: dy, wheel2: dx, wheel3: 0)?
                    .post(tap: .cghidEventTap)
            case .key(let code, let down, let flags):
                guard let e = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: down) else { continue }
                // Arrow and function keys carry marks of their own.
                e.flags = e.flags.intersection([.maskSecondaryFn, .maskNumericPad]).union(Self.flags(flags))
                e.post(tap: .cghidEventTap)
            case .type(let text):
                let units = Array(text.utf16)
                for down in [true, false] {
                    guard let e = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: down) else { continue }
                    e.flags = []
                    e.keyboardSetUnicodeString(stringLength: units.count, unicodeString: units)
                    e.post(tap: .cghidEventTap)
                }
            case .media(let key): media(key)
            case .openTerminal:
                if let app = NSWorkspace.shared.urlForApplication(withBundleIdentifier: "com.apple.Terminal") {
                    NSWorkspace.shared.openApplication(at: app, configuration: .init())
                }
            }
        }
    }

    private func pointer(_ motion: RemotePcPlanner.Motion, _ at: CGPoint, _ dx: Int, _ dy: Int,
                         _ button: RemotePcPlanner.Button, _ clicks: Int) {
        let type: CGEventType = switch (motion, button) {
        case (.move, _): .mouseMoved
        case (.drag, .left): .leftMouseDragged
        case (.drag, .right): .rightMouseDragged
        case (.drag, .middle): .otherMouseDragged
        case (.down, .left): .leftMouseDown
        case (.down, .right): .rightMouseDown
        case (.down, .middle): .otherMouseDown
        case (.up, .left): .leftMouseUp
        case (.up, .right): .rightMouseUp
        case (.up, .middle): .otherMouseUp
        }
        let which: CGMouseButton = switch button {
        case .left: .left
        case .right: .right
        case .middle: .center
        }
        guard let e = CGEvent(mouseEventSource: source, mouseType: type, mouseCursorPosition: at, mouseButton: which) else { return }
        e.setIntegerValueField(.mouseEventDeltaX, value: Int64(dx))
        e.setIntegerValueField(.mouseEventDeltaY, value: Int64(dy))
        if clicks > 0 { e.setIntegerValueField(.mouseEventClickState, value: Int64(clicks)) }
        e.post(tap: .cghidEventTap)
    }

    /// A media key as the keyboard sends it (`NX_SUBTYPE_AUX_CONTROL_BUTTONS`).
    private func media(_ key: Int) {
        for state in [0xA, 0xB] {
            NSEvent.otherEvent(with: .systemDefined, location: .zero, modifierFlags: .init(rawValue: UInt(state << 8)),
                               timestamp: 0, windowNumber: 0, context: nil, subtype: 8,
                               data1: key << 16 | state << 8, data2: -1)?
                .cgEvent?.post(tap: .cghidEventTap)
        }
    }

    private static func flags(_ m: RemotePcKeys.Modifiers) -> CGEventFlags {
        var f: CGEventFlags = []
        if m.contains(.command) { f.insert(.maskCommand) }
        if m.contains(.shift) { f.insert(.maskShift) }
        if m.contains(.option) { f.insert(.maskAlternate) }
        if m.contains(.control) { f.insert(.maskControl) }
        return f
    }
}

extension RemotePcPlanner.Input {
    init(_ e: RemotePcInput) {
        func press(_ p: RemotePcPress) -> RemotePcPlanner.Press {
            switch p {
            case .up: .up
            case .down: .down
            case .tap: .tap
            }
        }
        switch e {
        case .move(let dx, let dy): self = .move(dx: Int(dx), dy: Int(dy))
        case .moveTo(let x, let y): self = .moveTo(x: x, y: y)
        case .button(let b, let p):
            let button: RemotePcPlanner.Button = switch b {
            case .left: .left
            case .right: .right
            case .middle: .middle
            }
            self = .button(button, press(p))
        case .scroll(let dx, let dy): self = .scroll(dx: Int(dx), dy: Int(dy))
        case .key(let code, let p, let mods): self = .key(code: code, press: press(p), mods: mods)
        case .text(let text): self = .text(text)
        case .media(let a):
            let media: RemotePcPlanner.Media = switch a {
            case .playPause: .playPause
            case .next: .next
            case .previous: .previous
            case .volumeUp: .volumeUp
            case .volumeDown: .volumeDown
            case .mute: .mute
            case .stop: .stop
            }
            self = .media(media)
        case .lock: self = .lock
        }
    }
}
