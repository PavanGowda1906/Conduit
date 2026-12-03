import ConduitHelpers
import Foundation
import Testing

@Suite struct PcModeHotkeysTests {
    @Test func hasExactlyTwelveUniqueBindings() {
        let bindings = PcModeHotkeys.bindings
        #expect(bindings.count == 12)
        #expect(Set(bindings.map(\.id)).count == 12)
        #expect(!bindings.contains { $0.id == 0 })
        let combos = Set(bindings.map { "\($0.keyCode)/\($0.modifiers)" })
        #expect(combos.count == 12)
    }

    @Test func everyBindingUsesControlOption() {
        #expect(PcModeHotkeys.controlKey == 0x1000)
        #expect(PcModeHotkeys.optionKey == 0x0800)
        #expect(PcModeHotkeys.modifiers == 0x1800)
        for binding in PcModeHotkeys.bindings {
            #expect(binding.modifiers == 0x1800)
            #expect(binding.displayString.hasPrefix("⌃⌥"))
        }
    }

    @Test func keyCodesAndActionsMatchTheSpec() {
        let expected: [(UInt32, PcModeHotkeyAction, String)] = [
            (0x7B, .snapLeft, "⌃⌥←"),
            (0x7C, .snapRight, "⌃⌥→"),
            (0x7E, .monocle, "⌃⌥↑"),
            (0x12, .layout(.split50), "⌃⌥1"),
            (0x13, .layout(.split60), "⌃⌥2"),
            (0x14, .layout(.masterStack), "⌃⌥3"),
            (0x15, .layout(.grid2x2), "⌃⌥4"),
            (0x17, .layout(.monocle), "⌃⌥5"),
            (0x26, .focusNext, "⌃⌥J"),
            (0x28, .focusPrevious, "⌃⌥K"),
            (0x0D, .closeFocused, "⌃⌥W"),
            (0x31, .toggleAppDrawer, "⌃⌥Space"),
        ]
        let bindings = PcModeHotkeys.bindings
        #expect(bindings.count == expected.count)
        for (binding, (keyCode, action, display)) in zip(bindings, expected) {
            #expect(binding.keyCode == keyCode)
            #expect(binding.action == action)
            #expect(binding.displayString == display)
        }
    }

    @Test func digitsFollowTheSwitcherOrder() {
        let digitCodes: [UInt32] = [0x12, 0x13, 0x14, 0x15, 0x17]
        #expect(PcModeHotkeys.KeyCode.digits == digitCodes)
        let layouts = PcModeHotkeys.bindings.compactMap { binding -> TileLayout? in
            if case .layout(let layout) = binding.action { return layout }
            return nil
        }
        #expect(layouts == TileLayout.allCases)
        for (index, layout) in TileLayout.allCases.enumerated() {
            let binding = PcModeHotkeys.binding(for: .layout(layout))
            #expect(binding?.keyCode == digitCodes[index])
            #expect(binding?.keyName == "\(index + 1)")
        }
    }

    @Test func actionForIdRoundTrips() {
        for binding in PcModeHotkeys.bindings {
            #expect(PcModeHotkeys.action(forId: binding.id) == binding.action)
            #expect(PcModeHotkeys.binding(forId: binding.id) == binding)
            #expect(PcModeHotkeys.binding(for: binding.action)?.id == binding.id)
        }
        #expect(PcModeHotkeys.action(forId: 0) == nil)
        #expect(PcModeHotkeys.action(forId: 13) == nil)
        #expect(PcModeHotkeys.action(forId: .max) == nil)
    }

    @Test func drawerDisplayStringAndSignature() {
        #expect(PcModeHotkeys.displayString(for: .toggleAppDrawer) == "⌃⌥Space")
        let fourCC = "CdPM".utf8.reduce(UInt32(0)) { $0 << 8 | UInt32($1) }
        #expect(PcModeHotkeys.signature == fourCC)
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
