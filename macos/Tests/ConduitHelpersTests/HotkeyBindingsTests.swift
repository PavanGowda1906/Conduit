import ConduitHelpers
import Foundation
import Testing

/// The twelve PC Mode shortcuts that used to be fixed now ship as `ShortcutDefaults` and must keep
/// their key codes and glyphs.
@Suite struct PcModeDefaultShortcutsTests {
    private let original: [(ShortcutAction, UInt32, String)] = [
        (.pcSnapLeft, 0x7B, "⌃⌥←"),
        (.pcSnapRight, 0x7C, "⌃⌥→"),
        (.pcMonocle, 0x7E, "⌃⌥↑"),
        (.pcLayout1, 0x12, "⌃⌥1"),
        (.pcLayout2, 0x13, "⌃⌥2"),
        (.pcLayout3, 0x14, "⌃⌥3"),
        (.pcLayout4, 0x15, "⌃⌥4"),
        (.pcLayout5, 0x17, "⌃⌥5"),
        (.pcFocusNext, 0x26, "⌃⌥J"),
        (.pcFocusPrevious, 0x28, "⌃⌥K"),
        (.pcCloseWindow, 0x0D, "⌃⌥W"),
        (.pcToggleAppDrawer, 0x31, "⌃⌥Space"),
    ]

    @Test func theOriginalTwelveKeepTheirKeys() {
        for (action, keyCode, display) in original {
            let combo = ShortcutDefaults.combo(for: action)
            #expect(combo?.keyCode == keyCode, "\(action)")
            #expect(combo?.carbonModifiers == 0x1800, "\(action)")
            #expect(combo?.displayString == display, "\(action)")
            #expect(action.scope == .pcMode)
        }
    }

    @Test func theyComeFirstInThePcModeScope() {
        let pcActions = ShortcutAction.actions(in: .pcMode)
        #expect(Array(pcActions.prefix(12)) == original.map(\.0))
        let defaults = ShortcutDefaults.combos.filter { $0.key.scope == .pcMode }
        // The twelve and the seven of `PcModeShortcutListTests`.
        #expect(defaults.count == 20)
        #expect(Set(defaults.values).count == 20)
    }

    @Test func newPcModeSlotsStartUnassigned() {
        let added: [ShortcutAction] = [.pcMinimizeWindow, .pcBack, .pcHome, .pcOverview, .pcQuickSettings,
                                       .pcNotifications, .pcScreenshot, .pcScreenOff, .pcStop]
        for action in added {
            #expect(action.scope == .pcMode)
            #expect(ShortcutDefaults.combo(for: action) == nil, "\(action)")
        }
    }

    @Test func layoutDigitsFollowTheSwitcherOrder() {
        let layouts: [ShortcutAction] = [.pcLayout1, .pcLayout2, .pcLayout3, .pcLayout4, .pcLayout5]
        #expect(layouts.compactMap(\.tileLayout) == TileLayout.allCases)
        for layout in TileLayout.allCases {
            #expect(ShortcutAction.pcLayout(layout)?.tileLayout == layout)
        }
        #expect(ShortcutAction.pcSnapLeft.tileLayout == nil)
    }

    @Test func hotkeyIdsRoundTripAndSignature() {
        var seen = Set<UInt32>()
        for action in ShortcutAction.allCases {
            #expect(action.hotkeyId != 0)
            #expect(seen.insert(action.hotkeyId).inserted)
            #expect(ShortcutAction(hotkeyId: action.hotkeyId) == action)
        }
        #expect(ShortcutAction(hotkeyId: 0) == nil)
        #expect(ShortcutAction(hotkeyId: UInt32(ShortcutAction.allCases.count + 1)) == nil)
        let fourCC = "CdKS".utf8.reduce(UInt32(0)) { $0 << 8 | UInt32($1) }
        #expect(ShortcutDefaults.hotkeySignature == fourCC)
    }
}

@Suite struct WindowCycleTests {
    private func window(_ id: Int, zOrder: Int) -> PhoneTask {
        PhoneTask(taskId: id, rootTaskId: id, displayId: 91, component: "com.example.app\(id)/.Main",
                  bounds: PixelRect(left: 0, top: 0, right: 800, bottom: 600)!, isVisible: true, zOrder: zOrder)
    }

    @Test func emptyListHasNoNextOrPrevious() {
        #expect(WindowCycle.next(windows: [], focused: nil) == nil)
        #expect(WindowCycle.previous(windows: [], focused: 7) == nil)
    }

    @Test func singleWindowCyclesToItself() {
        let only = [window(7, zOrder: 0)]
        #expect(WindowCycle.next(windows: only, focused: 7)?.taskId == 7)
        #expect(WindowCycle.previous(windows: only, focused: 7)?.taskId == 7)
        #expect(WindowCycle.next(windows: only, focused: nil)?.taskId == 7)
    }

    @Test func nextAndPreviousWrapAround() {
        // Top first, as polled: 30 is focused.
        let windows = [window(30, zOrder: 0), window(10, zOrder: 1), window(20, zOrder: 2)]
        #expect(WindowCycle.next(windows: windows, focused: 30)?.taskId == 10)
        #expect(WindowCycle.next(windows: windows, focused: 10)?.taskId == 20)
        #expect(WindowCycle.next(windows: windows, focused: 20)?.taskId == 30)
        #expect(WindowCycle.previous(windows: windows, focused: 10)?.taskId == 30)
        #expect(WindowCycle.previous(windows: windows, focused: 30)?.taskId == 20)
        #expect(WindowCycle.previous(windows: windows, focused: 20)?.taskId == 10)
    }

    @Test func cycleVisitsEveryWindowDespiteZOrderChanges() {
        // Focusing a window moves it to the top; the cycle must still reach all of them.
        var windows = [window(1, zOrder: 0), window(2, zOrder: 1), window(3, zOrder: 2)]
        var focused = 1
        var visited: [Int] = []
        for _ in 0..<3 {
            guard let next = WindowCycle.next(windows: windows, focused: focused) else { break }
            visited.append(next.taskId)
            focused = next.taskId
            let rest = windows.filter { $0.taskId != next.taskId }
            windows = [window(next.taskId, zOrder: 0)] + rest.enumerated().map { window($1.taskId, zOrder: $0 + 1) }
        }
        #expect(visited == [2, 3, 1])
        // K undoes J.
        let afterNext = WindowCycle.next(windows: windows, focused: 2)!
        #expect(WindowCycle.previous(windows: windows, focused: afterNext.taskId)?.taskId == 2)
    }

    @Test func withoutFocusStartsAtTheEnds() {
        let windows = [window(20, zOrder: 0), window(10, zOrder: 1), window(30, zOrder: 2)]
        #expect(WindowCycle.next(windows: windows, focused: nil)?.taskId == 10)
        #expect(WindowCycle.previous(windows: windows, focused: nil)?.taskId == 30)
        // A focused id that is no longer listed counts as no focus.
        #expect(WindowCycle.next(windows: windows, focused: 99)?.taskId == 10)
    }
}
