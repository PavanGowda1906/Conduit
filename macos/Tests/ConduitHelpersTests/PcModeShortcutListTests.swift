import ConduitHelpers
import Testing

@Suite struct PcModeShortcutListTests {
    private let added: [ShortcutAction] = [.pcSwitchWindows, .pcShortcutList, .pcVolumeUp, .pcVolumeDown, .pcMute,
                                           .pcBrightnessUp, .pcBrightnessDown, .pcGameMode]

    @Test func everyPcModeShortcutIsInTheListOnce() {
        let listed = PcModeShortcutList.Group.allCases.flatMap(\.actions)
        #expect(listed.count == Set(listed).count)
        #expect(Set(listed) == Set(ShortcutAction.actions(in: .pcMode)))
        #expect(PcModeShortcutList.Group.allCases.allSatisfy { !$0.title.isEmpty && !$0.actions.isEmpty })
    }

    @Test func itShowsTheUsersOwnKeys() {
        let f6 = KeyCombo(0x61, [])
        let rows = PcModeShortcutList.rows(.windows, bindings: [.pcSnapLeft: KeyCombo(KeyCode.leftArrow, [.control, .option]), .pcMonocle: f6],
                                           unavailable: [.pcMonocle])
        func row(_ a: ShortcutAction) -> PcModeShortcutList.Row? { rows.first { $0.action == a } }
        #expect(row(.pcSnapLeft)?.keys == ["⌃", "⌥", "←"])
        #expect(row(.pcSnapLeft)?.isUnavailable == false)
        #expect(row(.pcMonocle)?.keys == ["F6"])
        #expect(row(.pcMonocle)?.isUnavailable == true)
        // Without a key it is listed too, so the user finds out that it exists.
        #expect(row(.pcSnapRight)?.keys == [])
        #expect(rows.map(\.action) == PcModeShortcutList.Group.windows.actions)
    }

    @Test func keysComeInTheOrderOfMacMenus() {
        #expect(PcModeShortcutList.keys(KeyCombo(KeyCode.space, [.command, .shift, .option, .control])) == ["⌃", "⌥", "⇧", "⌘", "Space"])
    }

    @Test func theSwipesInTheListAreTheOnesThereAre() {
        #expect(PcModeShortcutList.pointer.count >= 4)
        #expect(PcModeShortcutList.pointer.allSatisfy { !$0.how.isEmpty && !$0.what.isEmpty })
    }

    // MARK: The new shortcuts

    @Test func newShortcutsHaveKeysThatAreFree() {
        for action in added {
            #expect(action.scope == .pcMode)
            #expect(!action.title.isEmpty && !action.icon.isEmpty)
            let combo = ShortcutDefaults.combo(for: action)
            #expect(combo != nil, "\(action)")
            if let combo {
                #expect(ShortcutConflictChecker.validate(combo, for: .pcMode) == nil, "\(action)")
                #expect(combo.modifiers == [.control, .option], "\(action)")
            }
        }
        #expect(ShortcutConflictChecker.allConflicts(in: ShortcutDefaults.combos).isEmpty)
        #expect(ShortcutDefaults.combo(for: .pcSwitchWindows)?.displayString == "⌃⌥⇥")
        #expect(ShortcutDefaults.combo(for: .pcShortcutList)?.displayString == "⌃⌥/")
    }

    @Test func newShortcutsComeAfterTheOldOnes() {
        // A hot key's id is its place in the list.
        #expect(Array(ShortcutAction.actions(in: .pcMode).suffix(added.count)) == added)
    }

    @Test func whatGoesOnWhileAKeyIsHeld() {
        let repeating = ShortcutAction.allCases.filter { $0.repeatInterval != nil }
        #expect(Set(repeating) == [.pcSwitchWindows, .pcVolumeUp, .pcVolumeDown, .pcBrightnessUp, .pcBrightnessDown])
    }

    @Test func arrowsMoveTheSwitcher() {
        #expect(WindowSwitch.step(forKey: KeyCode.rightArrow) == true)
        #expect(WindowSwitch.step(forKey: KeyCode.downArrow) == true)
        #expect(WindowSwitch.step(forKey: KeyCode.leftArrow) == false)
        #expect(WindowSwitch.step(forKey: KeyCode.upArrow) == false)
        #expect(WindowSwitch.step(forKey: KeyCode.a) == nil)
    }
}
