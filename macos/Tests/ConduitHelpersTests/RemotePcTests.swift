import ConduitHelpers
import CoreGraphics
import Testing

@Suite struct RemotePcTests {
    private let main = CGRect(x: 0, y: 0, width: 1000, height: 600)
    private let second = CGRect(x: 1000, y: 100, width: 800, height: 400)

    private func plan(_ p: inout RemotePcPlanner, _ inputs: [RemotePcPlanner.Input], at: CGPoint = CGPoint(x: 500, y: 300),
                      now: Double = 100) -> [RemotePcPlanner.Output] {
        p.plan(inputs, pointer: at, displays: [main, second], now: now)
    }

    // MARK: Keys

    @Test func aPhonesKeysAreTheMacsKeys() {
        let same: [(UInt16, UInt16)] = [
            (30, 0x00), (46, 0x08), (47, 0x09), (45, 0x07), (44, 0x06), (31, 0x01), (33, 0x03), (20, 0x11), (17, 0x0D),
            (2, 0x12), (11, 0x1D), (28, 0x24), (15, 0x30), (57, 0x31), (14, 0x33), (1, 0x35), (111, 0x75),
            (102, 0x73), (107, 0x77), (104, 0x74), (109, 0x79), (103, 0x7E), (108, 0x7D), (105, 0x7B), (106, 0x7C),
            (59, 0x7A), (63, 0x60), (68, 0x6D), (87, 0x67), (88, 0x6F),
        ]
        for (phone, mac) in same { #expect(RemotePcKeys.virtualKey(evdev: phone) == mac, "\(phone)") }
        #expect(RemotePcKeys.virtualKey(evdev: 0) == nil)
        #expect(RemotePcKeys.virtualKey(evdev: 700) == nil)
        // No two keys of the phone are one key of the Mac.
        let all = (UInt16(1)...248).compactMap(RemotePcKeys.virtualKey)
        #expect(Set(all).count == all.count)
    }

    @Test func ctrlShortcutsAreCommandShortcuts() {
        var p = RemotePcPlanner()
        #expect(plan(&p, [.key(code: 46, press: .tap, mods: 1)]) == [
            .key(code: 0x37, down: true, flags: .command), .key(code: 0x08, down: true, flags: .command),
            .key(code: 0x08, down: false, flags: .command), .key(code: 0x37, down: false, flags: []),
        ])
        // Redo: two modifiers, let go in reverse.
        #expect(plan(&p, [.key(code: 44, press: .tap, mods: 3)]) == [
            .key(code: 0x37, down: true, flags: .command), .key(code: 0x38, down: true, flags: [.command, .shift]),
            .key(code: 0x06, down: true, flags: [.command, .shift]), .key(code: 0x06, down: false, flags: [.command, .shift]),
            .key(code: 0x38, down: false, flags: .command), .key(code: 0x37, down: false, flags: []),
        ])
        // Alt is Option and Super is Control.
        #expect(RemotePcKeys.modifiers(12) == [.option, .control])
    }

    @Test func shortcutsThatAreOthersOnAMac() {
        func chord(_ code: UInt16, _ mods: UInt8) -> RemotePcKeys.Meaning { RemotePcKeys.meaning(code: code, mods: mods) }
        #expect(chord(15, 4) == .chord(0x30, .command), "Alt+Tab switches apps: ⌘Tab")
        #expect(chord(15, 6) == .chord(0x30, [.command, .shift]))
        #expect(chord(62, 4) == .chord(0x0C, .command), "Alt+F4 closes the app: ⌘Q")
        #expect(chord(125, 0) == .chord(0x31, .command), "Super alone opens the launcher: Spotlight")
        #expect(chord(99, 0) == .chord(0x14, [.command, .shift]), "PrtSc: ⌘⇧3")
        #expect(chord(20, 5) == .openTerminal)
        #expect(chord(20, 1) == .chord(0x11, .command), "only with Alt as well")
        #expect(chord(700, 0) == .nothing)
    }

    // MARK: Pointer

    @Test func movesAddUpAndStayOnTheScreens() {
        var p = RemotePcPlanner()
        #expect(plan(&p, [.move(dx: 10, dy: -5), .move(dx: 2, dy: 1)]) == [
            .pointer(.move, at: CGPoint(x: 512, y: 296), dx: 12, dy: -4, button: .left, clicks: 0),
        ], "two moves in one message are one")
        // The Mac reports a moment late where the pointer is: the phone's own moves count on.
        #expect(plan(&p, [.move(dx: 1, dy: 0)], now: 100.05).last
                == .pointer(.move, at: CGPoint(x: 513, y: 296), dx: 1, dy: 0, button: .left, clicks: 0))
        // Someone used the real mouse meanwhile.
        #expect(plan(&p, [.move(dx: 1, dy: 0)], at: CGPoint(x: 20, y: 20), now: 105).last
                == .pointer(.move, at: CGPoint(x: 21, y: 20), dx: 1, dy: 0, button: .left, clicks: 0))
    }

    @Test func thePointerCrossesOnlyWhereTheScreensMeet() {
        let screens = [main, second]
        #expect(RemotePcPlanner.keepOn(screens, CGPoint(x: 1100, y: 300), from: CGPoint(x: 990, y: 300)) == CGPoint(x: 1100, y: 300))
        // Above the second screen there is nothing: it stops at the edge of the first.
        #expect(RemotePcPlanner.keepOn(screens, CGPoint(x: 1100, y: 50), from: CGPoint(x: 990, y: 50)) == CGPoint(x: 999, y: 50))
        #expect(RemotePcPlanner.keepOn(screens, CGPoint(x: -9, y: 900), from: CGPoint(x: 5, y: 590)) == CGPoint(x: 0, y: 599))
        #expect(RemotePcPlanner.keepOn([], CGPoint(x: 3, y: 4), from: .zero) == CGPoint(x: 3, y: 4))
    }

    @Test func aTapOnThePictureGoesToThatPlace() {
        var p = RemotePcPlanner()
        let out = plan(&p, [.moveTo(x: 65535, y: 0), .moveTo(x: 32768, y: 32768)])
        #expect(out.first == .pointer(.move, at: CGPoint(x: 999, y: 0), dx: 499, dy: -300, button: .left, clicks: 0))
        guard case .pointer(_, let at, _, _, _, _) = out.last else { Issue.record("no pointer"); return }
        #expect(abs(at.x - 500) < 1 && abs(at.y - 300) < 1)
    }

    @Test func quickTapsAreADoubleClick() {
        var p = RemotePcPlanner()
        func clicks(_ out: [RemotePcPlanner.Output]) -> [Int] {
            out.compactMap { if case .pointer(_, _, _, _, _, let n) = $0 { n } else { nil } }
        }
        #expect(clicks(plan(&p, [.button(.left, .tap)], now: 10)) == [1, 1])
        #expect(clicks(plan(&p, [.button(.left, .tap)], now: 10.3)) == [2, 2])
        #expect(clicks(plan(&p, [.button(.left, .tap)], now: 10.6)) == [3, 3], "selects the paragraph")
        #expect(clicks(plan(&p, [.button(.right, .tap)], now: 10.7)) == [1, 1], "another button")
        #expect(clicks(plan(&p, [.button(.right, .tap)], now: 12)) == [1, 1], "too late")
        _ = plan(&p, [.move(dx: 30, dy: 0)], now: 12.1)
        #expect(clicks(plan(&p, [.button(.right, .tap)], now: 12.2)) == [1, 1], "somewhere else")
    }

    @Test func movingWithAButtonDownDrags() {
        var p = RemotePcPlanner()
        let out = plan(&p, [.button(.left, .down), .move(dx: 5, dy: 5), .button(.left, .up), .move(dx: 1, dy: 1)])
        #expect(out == [
            .pointer(.down, at: CGPoint(x: 500, y: 300), dx: 0, dy: 0, button: .left, clicks: 1),
            .pointer(.drag, at: CGPoint(x: 505, y: 305), dx: 5, dy: 5, button: .left, clicks: 1),
            .pointer(.up, at: CGPoint(x: 505, y: 305), dx: 0, dy: 0, button: .left, clicks: 1),
            .pointer(.move, at: CGPoint(x: 506, y: 306), dx: 1, dy: 1, button: .left, clicks: 0),
        ])
    }

    /// Stop, a lost link or a dropped message: nothing the phone pressed stays pressed on the Mac.
    @Test func everythingHeldIsLetGo() {
        var p = RemotePcPlanner()
        _ = plan(&p, [.button(.left, .down), .key(code: 42, press: .down, mods: 0), .key(code: 30, press: .down, mods: 0)])
        let out = p.releaseAll(pointer: CGPoint(x: 1, y: 1), now: 101)
        #expect(out == [
            .pointer(.up, at: CGPoint(x: 1, y: 1), dx: 0, dy: 0, button: .left, clicks: 1),
            .key(code: 0x00, down: false, flags: .shift), .key(code: 0x38, down: false, flags: []),
        ])
        #expect(p.releaseAll(pointer: .zero, now: 102).isEmpty)
        // A release nobody pressed is not passed on.
        #expect(plan(&p, [.button(.left, .up), .key(code: 30, press: .up, mods: 0)]).isEmpty)
    }

    // MARK: Scrolling, text, media

    @Test func slowScrollingIsNotLost() {
        var p = RemotePcPlanner()
        // Down on the phone's wire is +; the Mac counts up as +.
        #expect(plan(&p, [.scroll(dx: 0, dy: 120)]) == [.scroll(dx: 0, dy: -60)])
        var sum: Int32 = 0
        for _ in 0..<120 { for case .scroll(_, let dy) in plan(&p, [.scroll(dx: 0, dy: 1)]) { sum += dy } }
        #expect(sum == -60)
        #expect(plan(&p, [.scroll(dx: 120, dy: 0)]) == [.scroll(dx: -60, dy: 0)])
    }

    @Test func textIsTypedWholeInSmallPieces() {
        let family = "👨‍👩‍👧‍👦"
        let long = String(repeating: "a", count: 18) + family + "é"
        let pieces = RemotePcPlanner.pieces(of: long)
        #expect(pieces.joined() == long)
        #expect(pieces.allSatisfy { $0.utf16.count <= 20 }, "the Mac takes 20 units at a time")
        #expect(pieces.contains { $0.contains(family) }, "a character is never cut in two")
        var p = RemotePcPlanner()
        #expect(plan(&p, [.text("a\nb\t")]) == [
            .type("a"), .key(code: 0x24, down: true, flags: []), .key(code: 0x24, down: false, flags: []),
            .type("b"), .key(code: 0x30, down: true, flags: []), .key(code: 0x30, down: false, flags: []),
        ])
    }

    @Test func mediaAndLock() {
        var p = RemotePcPlanner()
        #expect(plan(&p, [.media(.playPause), .media(.volumeUp)]) == [.media(16), .media(0)])
        #expect(plan(&p, [.media(.stop)]).isEmpty, "a Mac has no Stop key; Play would start the music")
        #expect(plan(&p, [.lock]) == [
            .key(code: 0x3B, down: true, flags: .control), .key(code: 0x37, down: true, flags: [.control, .command]),
            .key(code: 0x0C, down: true, flags: [.control, .command]), .key(code: 0x0C, down: false, flags: [.control, .command]),
            .key(code: 0x37, down: false, flags: .control), .key(code: 0x3B, down: false, flags: []),
        ])
    }

    // MARK: What the phone is told

    @Test func thePhoneIsToldWhatWorksHere() {
        let off = RemotePcStatus.build(allowed: false, controlling: true, canControl: true, canShow: true)
        #expect(!off.enabled && !off.controlling && off.caps == 0)
        #expect(off.detail.contains("Allow this phone to control this Mac"))

        let all = RemotePcStatus.build(allowed: true, controlling: true, canControl: true, canShow: true)
        #expect(all.enabled && all.controlling && all.caps == 255 && all.detail.isEmpty)

        let blind = RemotePcStatus.build(allowed: true, controlling: false, canControl: true, canShow: false)
        #expect(blind.caps & (8 | 16) == 0 && blind.caps & 3 == 3)
        #expect(blind.detail.contains("Screen Recording"))

        let look = RemotePcStatus.build(allowed: true, controlling: false, canControl: false, canShow: true)
        #expect(look.caps == 16 | 128, "without the pointer a tap on the picture does nothing")
        #expect(look.detail.contains("Accessibility"))
        for s in [off, all, blind, look, RemotePcStatus.build(allowed: true, controlling: false, canControl: false, canShow: false)] {
            #expect(s.detail.utf8.count <= 256 && s.backend.utf8.count <= 64)
        }
    }

    @Test func thePictureFitsWhatThePhoneAsksFor() {
        #expect(RemotePcPicture.size(width: 2560, height: 1664, maxEdge: 1600) == RemotePcPicture.Size(width: 1600, height: 1040))
        #expect(RemotePcPicture.size(width: 1000, height: 2000, maxEdge: 1600) == RemotePcPicture.Size(width: 800, height: 1600))
        #expect(RemotePcPicture.size(width: 1280, height: 800, maxEdge: 1600) == RemotePcPicture.Size(width: 1280, height: 800), "never larger")
        #expect(RemotePcPicture.size(width: 0, height: 0, maxEdge: 1600) == nil)
    }

    @Test func onlyPhonesTheUserAllowedMayControl() {
        #expect(!RemotePcAllowed([]).contains("a"))
        let one = RemotePcAllowed([]).setting("a", true)
        #expect(one.contains("a") && !one.contains("b") && !one.contains(nil))
        #expect(one.setting("a", true).peers == ["a"])
        #expect(one.setting("b", true).setting("a", false).peers == ["b"])
        // Unpaired phones are forgotten.
        #expect(one.setting("b", true).keeping(["b"]).peers == ["b"])
    }
}
