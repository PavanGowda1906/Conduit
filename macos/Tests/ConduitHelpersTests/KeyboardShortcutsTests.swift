import ConduitHelpers
import Foundation
import Testing

@Suite struct KeyComboTests {
    @Test func modifierBitsMatchCarbon() {
        #expect(ShortcutModifiers.command.rawValue == 0x0100)
        #expect(ShortcutModifiers.shift.rawValue == 0x0200)
        #expect(ShortcutModifiers.option.rawValue == 0x0800)
        #expect(ShortcutModifiers.control.rawValue == 0x1000)
        // Caps Lock (0x0400) and other bits are dropped.
        #expect(ShortcutModifiers(rawValue: 0x0400 | 0x0100) == .command)
    }

    @Test func displayUsesMacMenuOrder() {
        let all: ShortcutModifiers = [.command, .shift, .option, .control]
        #expect(all.symbols == "⌃⌥⇧⌘")
        #expect(KeyCombo(KeyCode.leftArrow, [.control, .option]).displayString == "⌃⌥←")
        #expect(KeyCombo(KeyCode.m, .command).displayString == "⌘M")
        #expect(KeyCombo(KeyCode.m, [.command, .shift]).displayString == "⇧⌘M")
        #expect(KeyCombo(KeyCode.space, [.control, .option]).displayString == "⌃⌥Space")
        #expect(KeyCombo(KeyCode.comma, .command).displayString == "⌘,")
        #expect(KeyCombo(KeyCode.digits[4], .command).displayString == "⌘5")
        #expect(KeyCombo(KeyCode.digits[9], .command).displayString == "⌘0")
    }

    @Test func specialAndFunctionKeyNames() {
        let names: [(UInt32, String)] = [
            (KeyCode.returnKey, "↩"), (KeyCode.tab, "⇥"), (KeyCode.delete, "⌫"), (KeyCode.forwardDelete, "⌦"),
            (KeyCode.escape, "⎋"), (KeyCode.upArrow, "↑"), (KeyCode.downArrow, "↓"), (KeyCode.rightArrow, "→"),
            (0x7A, "F1"), (0x60, "F5"), (0x6F, "F12"), (0x5A, "F20"), (0x4C, "⌤"), (0x53, "Num 1"),
        ]
        for (code, name) in names {
            #expect(KeyCode.name(for: code) == name)
        }
        #expect(KeyCode.functionKeyList.count == 20)
        #expect(KeyCode.functionKeys.count == 20)
        #expect(KeyCode.name(for: 0x66) == "Key 66")
    }

    @Test func menuKeyEquivalents() {
        #expect(KeyCombo(KeyCode.m, .command).menuKeyEquivalent == "m")
        #expect(KeyCombo(KeyCode.digits[0], .command).menuKeyEquivalent == "1")
        #expect(KeyCombo(KeyCode.comma, .command).menuKeyEquivalent == ",")
        #expect(KeyCombo(KeyCode.space, .control).menuKeyEquivalent == " ")
        #expect(KeyCombo(KeyCode.returnKey, .command).menuKeyEquivalent == "\r")
        // AppKit function-key characters: NSUpArrowFunctionKey, NSLeftArrowFunctionKey, NSF1FunctionKey.
        #expect(KeyCombo(KeyCode.upArrow, .command).menuKeyEquivalent == "\u{F700}")
        #expect(KeyCombo(KeyCode.leftArrow, .command).menuKeyEquivalent == "\u{F702}")
        #expect(KeyCombo(0x7A, []).menuKeyEquivalent == "\u{F704}")
        #expect(KeyCombo(0x5A, []).menuKeyEquivalent == "\u{F717}")
        // Keypad and media keys can't be told apart by a menu.
        #expect(KeyCombo(0x53, .command).menuKeyEquivalent == nil)
        #expect(KeyCombo(0x48, .command).menuKeyEquivalent == nil)
    }

    @Test func codableRoundTripAndShape() throws {
        let combo = KeyCombo(KeyCode.m, [.command, .shift])
        let data = try JSONEncoder().encode(combo)
        let json = try #require(try JSONSerialization.jsonObject(with: data) as? [String: Any])
        #expect(json["keyCode"] as? Int == 0x2E)
        #expect(json["modifiers"] as? Int == 0x0300)
        #expect(try JSONDecoder().decode(KeyCombo.self, from: data) == combo)
        #expect(Set([combo, KeyCombo(KeyCode.m, [.shift, .command])]).count == 1)
    }

    @Test func decodingRejectsOutOfRangeKeyCodes() {
        let bad = Data(#"{"keyCode":300,"modifiers":256}"#.utf8)
        #expect(throws: DecodingError.self) { try JSONDecoder().decode(KeyCombo.self, from: bad) }
    }
}

@Suite struct ShortcutCatalogTests {
    @Test func appDefaultsFollowTheSpec() {
        let expected: [(ShortcutAction, String)] = [
            (.showHome, "⌘1"), (.showFiles, "⌘2"), (.showApps, "⌘3"), (.showAlerts, "⌘4"),
            (.showMirror, "⌘5"), (.showActivity, "⌘6"), (.openSettings, "⌘,"), (.focusSearch, "⌘F"),
            (.refreshView, "⌘R"), (.toggleMirror, "⌘M"), (.openCommands, "⌘K"),
            (.showPhones, "⌘P"),
        ]
        for (action, display) in expected {
            #expect(ShortcutDefaults.combo(for: action)?.displayString == display, "\(action)")
        }
        let unassigned: [ShortcutAction] = [
            .toggleWorkspace, .toggleCamera, .toggleCameraRecording, .togglePcMode, .toggleClipboardSync, .toggleMount,
            .takeScreenshot,
            .togglePhoneScreenOff, .toggleWifi, .toggleMobileData, .toggleBluetooth, .toggleDoNotDisturb,
            .cycleRinger, .toggleLocation,
        ]
        for action in unassigned {
            #expect(ShortcutDefaults.combo(for: action) == nil, "\(action)")
        }
    }

    @Test func mirrorDefaultsCoverNavigationAndStop() {
        #expect(ShortcutDefaults.combo(for: .mirrorBack)?.displayString == "⌃⌥B")
        #expect(ShortcutDefaults.combo(for: .mirrorHome)?.displayString == "⌃⌥H")
        #expect(ShortcutDefaults.combo(for: .mirrorRecents)?.displayString == "⌃⌥R")
        #expect(ShortcutDefaults.combo(for: .mirrorStop)?.displayString == "⌃⌥Q")
        #expect(ShortcutDefaults.combo(for: .mirrorGameMode)?.displayString == "⌃⌥G")
        for action in [ShortcutAction.mirrorVolumeUp, .mirrorVolumeDown, .mirrorScreenOff, .mirrorScreenshot, .mirrorRotate] {
            #expect(ShortcutDefaults.combo(for: action) == nil)
        }
    }

    @Test func everyDefaultIsValidAndConflictFree() {
        for (action, combo) in ShortcutDefaults.combos {
            #expect(ShortcutConflictChecker.validate(combo, for: action.scope) == nil, "\(action)")
        }
        #expect(ShortcutConflictChecker.allConflicts(in: ShortcutDefaults.combos).isEmpty)
    }

    @Test func everyScopeHasActionsAndIdsAreUnique() {
        for scope in ShortcutScope.allCases {
            #expect(!ShortcutAction.actions(in: scope).isEmpty)
        }
        #expect(Set(ShortcutAction.allCases.map(\.rawValue)).count == ShortcutAction.allCases.count)
        #expect(ShortcutAction.actions(in: .appActions).contains(.cycleRinger))
        #expect(ShortcutAction.actions(in: .mirrorMode).count == 10)
        #expect(ShortcutAction.actions(in: .pcMode).count == 28)
    }

    @Test func searchMatchesTitleKeywordsScopeAndGlyphs() {
        #expect(ShortcutAction.showFiles.matches(query: "storage", combo: nil))
        #expect(ShortcutAction.showAlerts.matches(query: "Notif", combo: nil))
        #expect(ShortcutAction.mirrorBack.matches(query: "mirror back", combo: nil))
        #expect(!ShortcutAction.pcBack.matches(query: "mirror back", combo: nil))
        #expect(ShortcutAction.toggleMirror.matches(query: "⌘m", combo: KeyCombo(KeyCode.m, .command)))
        #expect(ShortcutAction.toggleCamera.matches(query: "unassigned", combo: nil))
        #expect(ShortcutAction.toggleCamera.matches(query: "  ", combo: nil))
    }

    @Test func toggleCameraRecordingIsAnUnassignedAppAction() throws {
        let action = ShortcutAction.toggleCameraRecording
        #expect(action.rawValue == "action.cameraRecording")
        #expect(ShortcutAction(rawValue: "action.cameraRecording") == action)
        #expect(action.scope == .appActions)
        #expect(action.title == "Toggle Camera Recording")
        #expect(action.icon == "fiber_manual_record")
        #expect(ShortcutDefaults.combo(for: action) == nil)
        // Listed right after Toggle Phone Camera in Actions & Toggles.
        let actions = ShortcutAction.actions(in: .appActions)
        let camera = try #require(actions.firstIndex(of: .toggleCamera))
        #expect(actions[camera + 1] == action)
        #expect(ShortcutAction(hotkeyId: action.hotkeyId) == action)
        for query in ["record", "camera recording", "video", "actions toggles", "unassigned"] {
            #expect(action.matches(query: query, combo: nil), "\(query)")
        }
        #expect(!action.matches(query: "mirror", combo: nil))
    }

    @Test func scopeOverlapIsSymmetric() {
        for a in ShortcutScope.allCases {
            #expect(a.overlaps(a))
            for b in ShortcutScope.allCases {
                #expect(a.overlaps(b) == b.overlaps(a))
            }
        }
        #expect(ShortcutScope.appNavigation.overlaps(.appActions))
        #expect(ShortcutScope.pcMode.overlaps(.appActions))
        #expect(!ShortcutScope.mirrorMode.overlaps(.pcMode))
        #expect(!ShortcutScope.mirrorMode.overlaps(.appNavigation))
        #expect(ShortcutScope.mirrorMode.usesSystemHotkeys)
        #expect(!ShortcutScope.appActions.usesSystemHotkeys)
    }
}

@Suite struct ShortcutConflictCheckerTests {
    @Test func bareTypingKeysNeedAChordModifier() {
        for scope in ShortcutScope.allCases {
            #expect(ShortcutConflictChecker.validate(KeyCombo(KeyCode.a, []), for: scope) == .needsModifier)
            #expect(ShortcutConflictChecker.validate(KeyCombo(KeyCode.a, .shift), for: scope) == .needsModifier)
            #expect(ShortcutConflictChecker.validate(KeyCombo(KeyCode.space, []), for: scope) == .needsModifier)
            #expect(ShortcutConflictChecker.validate(KeyCombo(KeyCode.leftArrow, []), for: scope) == .needsModifier)
            #expect(ShortcutConflictChecker.validate(KeyCombo(KeyCode.a, .option), for: scope) == nil)
            // F-keys may stand alone.
            #expect(ShortcutConflictChecker.validate(KeyCombo(0x60, []), for: scope) == nil)
            #expect(ShortcutConflictChecker.validate(KeyCombo(0x60, .shift), for: scope) == nil)
        }
    }

    @Test func modifierKeysAndReservedCombos() {
        #expect(ShortcutConflictChecker.validate(KeyCombo(0x37, .command), for: .pcMode) == .modifierOnly)
        #expect(ShortcutConflictChecker.validate(KeyCombo(KeyCode.tab, .command), for: .mirrorMode)
            == .reserved("the macOS app switcher"))
        #expect(ShortcutConflictChecker.validate(KeyCombo(KeyCode.space, .command), for: .appActions) == .reserved("Spotlight"))
        // Conduit's own menu items only matter while Conduit is the active app.
        #expect(ShortcutConflictChecker.validate(KeyCombo(KeyCode.q, .command), for: .appNavigation) == .reserved("Quit Conduit"))
        #expect(ShortcutConflictChecker.validate(KeyCombo(KeyCode.c, .command), for: .appActions) == .reserved("Copy"))
        #expect(ShortcutConflictChecker.validate(KeyCombo(KeyCode.q, .command), for: .mirrorMode) == nil)
        // Keypad keys have no menu key equivalent.
        #expect(ShortcutConflictChecker.validate(KeyCombo(0x53, .command), for: .appActions) == .unsupportedKey)
        #expect(ShortcutConflictChecker.validate(KeyCombo(0x53, .command), for: .pcMode) == nil)
        #expect(ShortcutValidationError.needsModifier.message.contains("⌘"))
    }

    @Test func sameAndOverlappingScopesCollide() {
        let cmdM = KeyCombo(KeyCode.m, .command)
        let bindings: [ShortcutAction: KeyCombo] = [.toggleMirror: cmdM]
        // Same scope.
        #expect(ShortcutConflictChecker.conflicts(for: .toggleCamera, combo: cmdM, in: bindings) == [.toggleMirror])
        // App Navigation and Actions share the menu bar.
        #expect(ShortcutConflictChecker.conflicts(for: .showHome, combo: cmdM, in: bindings) == [.toggleMirror])
        // PC Mode hot keys stay live while its panels (part of Conduit) are key.
        #expect(ShortcutConflictChecker.conflicts(for: .pcBack, combo: cmdM, in: bindings) == [.toggleMirror])
        // The Mirror window is another app: no overlap with the menu bar.
        #expect(ShortcutConflictChecker.conflicts(for: .mirrorBack, combo: cmdM, in: bindings).isEmpty)
        // An action never conflicts with itself.
        #expect(ShortcutConflictChecker.conflicts(for: .toggleMirror, combo: cmdM, in: bindings).isEmpty)
    }

    @Test func mirrorAndPcModeMayShareCombos() {
        let combo = KeyCombo(KeyCode.b, [.control, .option])
        let bindings: [ShortcutAction: KeyCombo] = [.mirrorBack: combo, .pcBack: combo]
        #expect(ShortcutConflictChecker.allConflicts(in: bindings).isEmpty)
    }

    @Test func allConflictsListsEveryParty() {
        let combo = KeyCombo(KeyCode.k, [.control, .option])
        let bindings: [ShortcutAction: KeyCombo] = [
            .pcFocusPrevious: combo, .pcBack: combo, .showApps: combo, .mirrorBack: combo,
        ]
        let all = ShortcutConflictChecker.allConflicts(in: bindings)
        #expect(all[.pcFocusPrevious] == [.showApps, .pcBack])
        #expect(all[.pcBack] == [.showApps, .pcFocusPrevious])
        #expect(all[.showApps] == [.pcFocusPrevious, .pcBack])
        #expect(all[.mirrorBack] == nil)
    }
}

@MainActor
@Suite struct ShortcutStoreTests {
    private func makeDefaults() -> (UserDefaults, String) {
        let name = "conduit.tests.shortcuts.\(UUID().uuidString)"
        return (UserDefaults(suiteName: name)!, name)
    }

    private func storedJSON(_ defaults: UserDefaults) throws -> [String: Any]? {
        guard let data = defaults.data(forKey: ShortcutStore.defaultsKey) else { return nil }
        return try JSONSerialization.jsonObject(with: data) as? [String: Any]
    }

    @Test func freshStoreUsesDefaultsAndWritesNothing() throws {
        let (defaults, name) = makeDefaults()
        defer { UserDefaults().removePersistentDomain(forName: name) }
        let store = ShortcutStore(defaults: defaults)
        #expect(store.combo(for: .toggleMirror) == KeyCombo(KeyCode.m, .command))
        #expect(store.combo(for: .toggleCamera) == nil)
        #expect(store.bindings == ShortcutDefaults.combos)
        #expect(store.bindings(in: .mirrorMode).count == 5)
        #expect(!store.hasCustomizations)
        #expect(try storedJSON(defaults) == nil)
    }

    @Test func assignPersistsOnlyOverrides() throws {
        let (defaults, name) = makeDefaults()
        defer { UserDefaults().removePersistentDomain(forName: name) }
        let store = ShortcutStore(defaults: defaults)
        var changes = 0
        let sub = store.didChange.sink { changes += 1 }
        defer { sub.cancel() }

        let cmdShiftK = KeyCombo(KeyCode.k, [.command, .shift])
        #expect(store.assign(cmdShiftK, to: .toggleCamera) == .saved)
        #expect(store.combo(for: .toggleCamera) == cmdShiftK)
        #expect(store.isCustomized(.toggleCamera))
        #expect(changes == 1)

        let json = try #require(try storedJSON(defaults))
        #expect(json["version"] as? Int == 1)
        let bindings = try #require(json["bindings"] as? [String: [String: Any]])
        #expect(bindings.count == 1)
        #expect(bindings["action.camera"]?["keyCode"] as? Int == Int(KeyCode.k))
        #expect(bindings["action.camera"]?["modifiers"] as? Int == 0x0300)

        // A second store on the same defaults sees it.
        let reloaded = ShortcutStore(defaults: defaults)
        #expect(reloaded.combo(for: .toggleCamera) == cmdShiftK)
        #expect(reloaded.combo(for: .toggleMirror) == KeyCombo(KeyCode.m, .command))
    }

    @Test func cameraRecordingCanBeBoundAndConflictsWithOtherAppShortcuts() throws {
        let (defaults, name) = makeDefaults()
        defer { UserDefaults().removePersistentDomain(forName: name) }
        let store = ShortcutStore(defaults: defaults)
        #expect(store.combo(for: .toggleCameraRecording) == nil)

        let ctrlOptCmdR = KeyCombo(KeyCode.r, [.control, .option, .command])
        #expect(store.assign(ctrlOptCmdR, to: .toggleCameraRecording) == .saved)
        #expect(ShortcutStore(defaults: defaults).combo(for: .toggleCameraRecording) == ctrlOptCmdR)
        let bindings = try #require(try storedJSON(defaults)?["bindings"] as? [String: Any])
        #expect(bindings["action.cameraRecording"] != nil)

        // ⌘M is Toggle Mirror's: the same menu bar, so it is a conflict.
        #expect(store.assign(KeyCombo(KeyCode.m, .command), to: .toggleCameraRecording) == .conflict([.toggleMirror]))
        #expect(store.combo(for: .toggleCameraRecording) == ctrlOptCmdR)
    }

    @Test func assigningTheDefaultAgainRemovesTheOverride() throws {
        let (defaults, name) = makeDefaults()
        defer { UserDefaults().removePersistentDomain(forName: name) }
        let store = ShortcutStore(defaults: defaults)
        #expect(store.assign(KeyCombo(KeyCode.m, .command), to: .toggleMirror) == .unchanged)
        #expect(store.assign(KeyCombo(KeyCode.m, [.command, .option]), to: .toggleMirror) == .saved)
        #expect(store.isCustomized(.toggleMirror))
        #expect(store.assign(KeyCombo(KeyCode.m, .command), to: .toggleMirror) == .saved)
        #expect(!store.isCustomized(.toggleMirror))
        #expect(try storedJSON(defaults) == nil)
    }

    @Test func invalidAndConflictingAssignmentsAreNotSaved() {
        let (defaults, name) = makeDefaults()
        defer { UserDefaults().removePersistentDomain(forName: name) }
        let store = ShortcutStore(defaults: defaults)
        #expect(store.assign(KeyCombo(KeyCode.a, []), to: .pcBack) == .invalid(.needsModifier))
        #expect(store.assign(KeyCombo(KeyCode.q, .command), to: .toggleCamera) == .invalid(.reserved("Quit Conduit")))
        #expect(store.assign(KeyCombo(KeyCode.m, .command), to: .toggleCamera) == .conflict([.toggleMirror]))
        #expect(store.combo(for: .toggleCamera) == nil)
        #expect(!store.hasCustomizations)
    }

    @Test func reassignTakesTheComboAndUnassignsTheOthers() throws {
        let (defaults, name) = makeDefaults()
        defer { UserDefaults().removePersistentDomain(forName: name) }
        let store = ShortcutStore(defaults: defaults)
        let cmdM = KeyCombo(KeyCode.m, .command)
        #expect(store.reassign(cmdM, to: .toggleCamera) == .saved)
        #expect(store.combo(for: .toggleCamera) == cmdM)
        #expect(store.combo(for: .toggleMirror) == nil)
        #expect(store.overrides[.toggleMirror] == .unassigned)

        let bindings = try #require(try storedJSON(defaults)?["bindings"] as? [String: [String: Any]])
        #expect(bindings["action.mirror"]?["unassigned"] as? Bool == true)
        #expect(ShortcutStore(defaults: defaults).combo(for: .toggleMirror) == nil)
        #expect(store.reassign(cmdM, to: .toggleCamera) == .unchanged)
    }

    @Test func unassignAndUnassignedNilBindings() {
        let (defaults, name) = makeDefaults()
        defer { UserDefaults().removePersistentDomain(forName: name) }
        let store = ShortcutStore(defaults: defaults)
        store.unassign(.pcToggleAppDrawer)
        #expect(store.combo(for: .pcToggleAppDrawer) == nil)
        #expect(store.bindings[.pcToggleAppDrawer] == nil)
        #expect(store.bindings(in: .pcMode).count == 18)
        // Unassigning an action that ships unassigned stores nothing.
        store.unassign(.toggleCamera)
        #expect(store.overrides[.toggleCamera] == nil)
        // Its old combo is free again.
        #expect(store.assign(KeyCombo(KeyCode.space, [.control, .option]), to: .pcOverview) == .saved)
    }

    @Test func resetActionAndResetAll() throws {
        let (defaults, name) = makeDefaults()
        defer { UserDefaults().removePersistentDomain(forName: name) }
        let store = ShortcutStore(defaults: defaults)
        store.unassign(.toggleMirror)
        #expect(store.assign(KeyCombo(0x60, []), to: .mirrorScreenshot) == .saved)
        #expect(store.assign(KeyCombo(KeyCode.leftArrow, [.control, .option, .command]), to: .pcSnapLeft) == .saved)

        store.reset(action: .toggleMirror)
        #expect(store.combo(for: .toggleMirror) == KeyCombo(KeyCode.m, .command))
        #expect(!store.isCustomized(.toggleMirror))
        #expect(store.isCustomized(.mirrorScreenshot))

        var changes = 0
        let sub = store.didChange.sink { changes += 1 }
        defer { sub.cancel() }
        store.resetAll()
        #expect(changes == 1)
        #expect(!store.hasCustomizations)
        #expect(store.bindings == ShortcutDefaults.combos)
        #expect(try storedJSON(defaults) == nil)
        store.resetAll()
        #expect(changes == 1)
    }

    @Test func unknownIdsSurviveAndJunkIsIgnored() throws {
        let (defaults, name) = makeDefaults()
        defer { UserDefaults().removePersistentDomain(forName: name) }
        let raw = #"""
        {"version":1,"bindings":{
          "future.action":{"keyCode":3,"modifiers":4352},
          "action.camera":{"keyCode":40,"modifiers":768},
          "action.mount":{"keyCode":999,"modifiers":256},
          "nav.home":{"unassigned":true}
        }}
        """#
        defaults.set(Data(raw.utf8), forKey: ShortcutStore.defaultsKey)
        let store = ShortcutStore(defaults: defaults)
        #expect(store.combo(for: .toggleCamera) == KeyCombo(KeyCode.k, [.command, .shift]))
        #expect(store.combo(for: .toggleMount) == nil)
        #expect(store.overrides[.toggleMount] == nil)
        #expect(store.combo(for: .showHome) == nil)

        // A later change writes the unknown entry back untouched.
        #expect(store.assign(KeyCombo(0x61, []), to: .takeScreenshot) == .saved)
        let bindings = try #require(try storedJSON(defaults)?["bindings"] as? [String: [String: Any]])
        #expect(bindings["future.action"]?["keyCode"] as? Int == 3)
        #expect(bindings["future.action"]?["modifiers"] as? Int == 4352)
        #expect(bindings["action.screenshot"] != nil)
    }

    /// "Go to Settings" is gone and Activity moved to ⌘6; a list saved by an older build may hold both.
    @Test func anOlderListKeepsItsKeysWhenADefaultMovesOntoOne() throws {
        let (defaults, name) = makeDefaults()
        defer { UserDefaults().removePersistentDomain(forName: name) }
        let cmd6 = KeyCombo(KeyCode.digits[5], .command)
        let raw = """
        {"version":1,"bindings":{
          "nav.settings":{"unassigned":true},
          "action.mount":{"keyCode":\(cmd6.keyCode),"modifiers":\(cmd6.modifiers.rawValue)},
          "action.camera":{"keyCode":40,"modifiers":768}
        }}
        """
        defaults.set(Data(raw.utf8), forKey: ShortcutStore.defaultsKey)
        let store = ShortcutStore(defaults: defaults)
        #expect(store.combo(for: .toggleMount) == cmd6)
        #expect(store.combo(for: .toggleCamera) == KeyCombo(KeyCode.k, [.command, .shift]))
        // The user's own choice wins: Activity waits for a key instead of sharing ⌘6.
        #expect(store.combo(for: .showActivity) == nil)
        #expect(ShortcutConflictChecker.allConflicts(in: store.bindings).isEmpty)
        // Everything else keeps its default.
        #expect(store.combo(for: .showMirror) == KeyCombo(KeyCode.digits[4], .command))
        // Loading alone writes nothing.
        let bindings = try #require(try storedJSON(defaults)?["bindings"] as? [String: Any])
        #expect(bindings.count == 3)
    }

    /// Activity only waits for ⌘6: it takes the key as soon as it is free, and nothing about the wait is saved.
    @Test func aDefaultThatYieldedComesBackWhenItsKeyIsFree() throws {
        let (defaults, name) = makeDefaults()
        defer { UserDefaults().removePersistentDomain(forName: name) }
        let cmd6 = KeyCombo(KeyCode.digits[5], .command)
        defaults.set(Data(#"{"version":1,"bindings":{"action.mount":{"keyCode":\#(cmd6.keyCode),"modifiers":\#(cmd6.modifiers.rawValue)}}}"#.utf8),
                     forKey: ShortcutStore.defaultsKey)
        let store = ShortcutStore(defaults: defaults)
        #expect(store.combo(for: .showActivity) == nil)
        #expect(!store.isCustomized(.showActivity), "the user never touched it")

        // An unrelated change must not save the wait as the user's choice.
        store.unassign(.toggleCamera)
        let saved = try #require(try storedJSON(defaults)?["bindings"] as? [String: Any])
        #expect(saved["nav.activity"] == nil)

        store.reset(action: .toggleMount)
        #expect(store.combo(for: .showActivity) == cmd6)
        #expect(ShortcutStore(defaults: defaults).combo(for: .showActivity) == cmd6)
    }

    /// "Restore default" on a key someone else holds: the row can say who, and take the key back.
    @Test func aWaitingDefaultSaysWhoHoldsItsKey() throws {
        let (defaults, name) = makeDefaults()
        defer { UserDefaults().removePersistentDomain(forName: name) }
        let cmd1 = KeyCombo(KeyCode.digits[0], .command)
        let store = ShortcutStore(defaults: defaults)
        #expect(store.waitingDefault(for: .showHome) == nil, "it has its key")
        #expect(store.reassign(cmd1, to: .toggleMount) == .saved)
        #expect(store.waitingDefault(for: .showHome) == nil, "cleared on purpose, so it is not waiting")

        store.reset(action: .showHome)
        #expect(store.combo(for: .showHome) == nil)
        #expect(store.waitingDefault(for: .showHome) == ShortcutStore.WaitingDefault(combo: cmd1, holders: [.toggleMount]))

        // Clearing a waiting shortcut is a choice: it stays clear when the key is free again.
        store.unassign(.showHome)
        store.reset(action: .toggleMount)
        #expect(store.combo(for: .showHome) == nil)
        #expect(store.waitingDefault(for: .showHome) == nil)

        // Taking the key back restores the plain default.
        #expect(store.assign(cmd1, to: .toggleMount) == .saved)
        store.reset(action: .showHome)
        #expect(store.reassign(cmd1, to: .showHome) == .saved)
        #expect(store.combo(for: .showHome) == cmd1)
        #expect(!store.isCustomized(.showHome))
        #expect(store.combo(for: .toggleMount) == nil)
    }

    /// Keys that followed the old pill (Activity, Mirror, Settings on ⌘5 to ⌘7) follow the new one.
    @Test func keysInTheOldPillOrderMoveToTheNewOrder() {
        func load(_ mirror: UInt32) -> ShortcutStore {
            let (defaults, name) = makeDefaults()
            defer { UserDefaults().removePersistentDomain(forName: name) }
            let cmd = ShortcutModifiers.command.rawValue
            defaults.set(Data("""
            {"version":1,"bindings":{
              "nav.activity":{"keyCode":\(KeyCode.digits[4]),"modifiers":\(cmd)},
              "nav.mirror":{"keyCode":\(mirror),"modifiers":\(cmd)},
              "nav.settings":{"keyCode":\(KeyCode.digits[6]),"modifiers":\(cmd)}
            }}
            """.utf8), forKey: ShortcutStore.defaultsKey)
            return ShortcutStore(defaults: defaults)
        }
        let old = load(KeyCode.digits[5])
        #expect(old.combo(for: .showMirror) == KeyCombo(KeyCode.digits[4], .command))
        #expect(old.combo(for: .showActivity) == KeyCombo(KeyCode.digits[5], .command))
        // Any other list is the user's own and stays.
        let own = load(KeyCode.digits[8])
        #expect(own.combo(for: .showMirror) == KeyCombo(KeyCode.digits[8], .command))
        #expect(own.combo(for: .showActivity) == KeyCombo(KeyCode.digits[4], .command))
    }

    @Test func aCustomActivityKeyIsKept() {
        let (defaults, name) = makeDefaults()
        defer { UserDefaults().removePersistentDomain(forName: name) }
        let raw = #"{"version":1,"bindings":{"nav.activity":{"keyCode":40,"modifiers":768}}}"#
        defaults.set(Data(raw.utf8), forKey: ShortcutStore.defaultsKey)
        #expect(ShortcutStore(defaults: defaults).combo(for: .showActivity) == KeyCombo(KeyCode.k, [.command, .shift]))
    }

    @Test func corruptDataFallsBackToDefaults() {
        let (defaults, name) = makeDefaults()
        defer { UserDefaults().removePersistentDomain(forName: name) }
        defaults.set(Data("not json".utf8), forKey: ShortcutStore.defaultsKey)
        let store = ShortcutStore(defaults: defaults)
        #expect(store.bindings == ShortcutDefaults.combos)
    }
}
