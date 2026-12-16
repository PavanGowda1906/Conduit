import Testing
@testable import ConduitHelpers

struct PhoneKeysTests {
    private func map(
        _ code: UInt16, _ chars: String? = nil, ignoring: String? = nil,
        cmd: Bool = false, shift: Bool = false, opt: Bool = false, ctrl: Bool = false
    ) -> PhoneKeys.Action {
        PhoneKeys.map(
            keyCode: code, characters: chars, charactersIgnoringModifiers: ignoring ?? chars,
            command: cmd, shift: shift, option: opt, control: ctrl
        )
    }

    @Test func printableKeysTypeText() {
        #expect(map(0, "a") == .text("a"))
        #expect(map(0, "A", shift: true) == .text("A"))
        #expect(map(14, "é", opt: true) == .text("é"))
        #expect(map(49, " ") == .text(" "))
        // A dead key produces nothing yet; function keys use private-use code points.
        #expect(map(14, "", opt: true) == .ignore)
        #expect(map(122, "\u{F704}") == .ignore)
    }

    @Test func editingKeysBecomeAndroidKeys() {
        #expect(map(36, "\r") == .key(code: 66, meta: 0))
        #expect(map(76, "\u{3}") == .key(code: 66, meta: 0))
        #expect(map(48, "\t", shift: true) == .key(code: 61, meta: 0x1))
        #expect(map(51, "\u{7F}") == .key(code: 67, meta: 0))
        #expect(map(51, "\u{7F}", opt: true) == .key(code: 67, meta: 0x1000))
        #expect(map(117, "\u{F728}") == .key(code: 112, meta: 0))
        #expect(map(123, "\u{F702}", shift: true, opt: true) == .key(code: 21, meta: 0x1001))
        #expect(map(126, "\u{F700}") == .key(code: 19, meta: 0))
        #expect(map(116, "\u{F72C}") == .key(code: 92, meta: 0))
    }

    @Test func commandShortcutsUseThePhonesEditMenuOrStayOnTheMac() {
        #expect(map(0, "a", cmd: true) == .edit(.selectAll))
        #expect(map(8, "c", cmd: true) == .edit(.copy))
        #expect(map(7, "x", cmd: true) == .edit(.cut))
        #expect(map(9, "v", cmd: true) == .pasteFromMac)
        #expect(map(6, "z", cmd: true) == .key(code: 54, meta: 0x1000))
        #expect(map(6, "z", ignoring: "Z", cmd: true, shift: true) == .key(code: 54, meta: 0x1001))
        #expect(map(123, "\u{F702}", cmd: true) == .key(code: 122, meta: 0))
        #expect(map(125, "\u{F701}", cmd: true, shift: true) == .key(code: 123, meta: 0x1001))
        // Window and app shortcuts belong to the Mac.
        #expect(map(13, "w", cmd: true) == .ignore)
        #expect(map(12, "q", cmd: true) == .ignore)
        #expect(map(0, "a", ctrl: true) == .ignore)
    }

    @Test func escapeIsBack() {
        #expect(map(53, "\u{1B}") == .back)
        #expect(map(53, "\u{1B}", cmd: true) == .back)
    }

    @Test func queueKeepsTypingInOrderWithClicksAndMergesText() {
        var q = PhoneInputQueue()
        q.down(x: 0.5, y: 0.5, at: 0)
        q.up(x: 0.5, y: 0.5, at: 0.05)
        q.text("he")
        q.text("llo")
        q.key(code: 66, meta: 0)
        q.text("!")
        #expect(q.next() == .touch(.init(action: .down, points: [.init(x: 0.5, y: 0.5, dtMs: 0)])))
        #expect(q.next() == .touch(.init(action: .up, points: [.init(x: 0.5, y: 0.5, dtMs: 50)])))
        #expect(q.next() == .text("hello"))
        #expect(q.next() == .key(code: 66, meta: 0))
        #expect(q.next() == .text("!"))
        #expect(q.next() == nil)
    }

    @Test func backWaitsForTheTypingBeforeIt() {
        var q = PhoneInputQueue()
        q.text("done")
        q.back()
        q.text("x")
        #expect(q.next() == .text("done"))
        #expect(q.next() == .back)
        #expect(q.next() == .text("x"))
    }

    @Test func longTextIsSplitOnCharacterBoundaries() {
        let long = String(repeating: "✓", count: 500) // 3 bytes each: 1500 bytes
        let pieces = PhoneInputQueue.pieces(long)
        #expect(pieces.count == 2)
        #expect(pieces.allSatisfy { $0.utf8.count <= PhoneInputQueue.maxTextBytes })
        #expect(pieces.joined() == long)
        var q = PhoneInputQueue()
        q.text(long)
        if case .text(let a)? = q.next(), case .text(let b)? = q.next() {
            #expect(a + b == long)
        } else {
            Issue.record("two text items")
        }
    }

    @Test func wheelStepsMergeAndClamp() {
        var q = PhoneInputQueue()
        q.wheel(x: 0.5, y: 0.5, dx: 0, dy: -0.6)
        q.wheel(x: 0.6, y: 0.5, dx: 0, dy: -0.6)
        #expect(q.next() == .wheel(x: 0.6, y: 0.5, dx: 0, dy: -1))
        q.wheel(x: 0.5, y: 0.5, dx: .nan, dy: 0)
        #expect(q.isEmpty)
    }
}
