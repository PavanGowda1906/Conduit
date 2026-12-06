// Port of macos/Tests/ConduitHelpersTests/KeyboardShortcutsTests.swift + HotkeyBindingsTests.swift
// (PC Mode defaults, layout order, hotkey ids), adapted to Windows virtual keys and key names.

import 'dart:convert';

import 'package:conduit_windows/shortcuts/keyboard_shortcuts.dart';
import 'package:conduit_windows/shortcuts/shortcut_store.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

const _ctrl = ShortcutModifiers.ctrl;
const _alt = ShortcutModifiers.alt;
const _shift = ShortcutModifiers.shift;
const _win = ShortcutModifiers.win;
const _ctrlAlt = ShortcutModifiers.ctrlAlt;
const _w = KeyStyle.windows;
const _m = KeyStyle.mac;

int _k(String c) => VirtualKey.letter(c);
int _d(int n) => VirtualKey.digit(n);

void main() {
  group('KeyCombo', () {
    test('modifier bits match RegisterHotKey', () {
      expect(ShortcutModifiers.alt.bits, 0x1);
      expect(ShortcutModifiers.ctrl.bits, 0x2);
      expect(ShortcutModifiers.shift.bits, 0x4);
      expect(ShortcutModifiers.win.bits, 0x8);
      // MOD_NOREPEAT (0x4000) and other bits are dropped.
      expect(ShortcutModifiers(0x4000 | 0x2), ShortcutModifiers.ctrl);
      expect((_ctrl | _alt).hasChordModifier, isTrue);
      expect(_shift.hasChordModifier, isFalse);
      expect(_win.hasChordModifier, isTrue);
    });

    test('Windows display order and names', () {
      final all = _ctrl | _alt | _shift | _win;
      expect(all.names(_w), ['Win', 'Ctrl', 'Alt', 'Shift']);
      expect(const KeyCombo(VirtualKey.left, _ctrlAlt).display(_w), 'Ctrl+Alt+Left');
      expect(KeyCombo(_k('M'), _ctrl).display(_w), 'Ctrl+M');
      expect(KeyCombo(_k('M'), _ctrl | _shift).display(_w), 'Ctrl+Shift+M');
      expect(const KeyCombo(VirtualKey.space, _ctrlAlt).display(_w), 'Ctrl+Alt+Space');
      expect(const KeyCombo(VirtualKey.comma, _ctrl).display(_w), 'Ctrl+,');
      expect(KeyCombo(_d(5), _ctrl).display(_w), 'Ctrl+5');
      expect(KeyCombo(_d(0), _ctrl).display(_w), 'Ctrl+0');
      expect(KeyCombo(VirtualKey.f(5)).display(_w), 'F5');
    });

    test('macOS dev builds show Mac glyphs (Ctrl is ⌘, Win is ⌃)', () {
      final all = _ctrl | _alt | _shift | _win;
      expect(all.prefix(_m), '⌃⌥⇧⌘');
      expect(const KeyCombo(VirtualKey.left, _ctrlAlt).display(_m), '⌥⌘←');
      expect(KeyCombo(_k('M'), _ctrl | _shift).display(_m), '⇧⌘M');
      expect(KeyCombo(_d(1), _ctrl).display(_m), '⌘1');
      final mods = ShortcutModifiers.fromPressed(control: true, alt: true, shift: false, meta: true, style: _m);
      expect(mods, _ctrl | _alt | _win);
      final winMods = ShortcutModifiers.fromPressed(control: true, alt: false, shift: true, meta: true, style: _w);
      expect(winMods, _ctrl | _shift | _win);
    });

    test('special and function key names', () {
      final names = <(int, String)>[
        (VirtualKey.enter, 'Enter'), (VirtualKey.tab, 'Tab'), (VirtualKey.backspace, 'Backspace'),
        (VirtualKey.delete, 'Delete'), (VirtualKey.escape, 'Esc'), (VirtualKey.up, 'Up'), (VirtualKey.down, 'Down'),
        (VirtualKey.right, 'Right'), (0x70, 'F1'), (0x74, 'F5'), (0x7B, 'F12'), (0x87, 'F24'), (0x61, 'Num 1'),
        (0xAF, 'Volume Up'), (0xDC, r'\'),
      ];
      for (final (code, name) in names) {
        expect(VirtualKey.name(code), name, reason: '$code');
      }
      expect(VirtualKey.name(0xE7), 'Key E7');
      expect(VirtualKey.isFunctionKey(0x6F), isFalse);
      expect(VirtualKey.isFunctionKey(0x88), isFalse);
    });

    test('Flutter keys map to virtual keys', () {
      expect(VirtualKey.fromKeys(LogicalKeyboardKey.keyM, PhysicalKeyboardKey.keyM), 0x4D);
      expect(VirtualKey.fromKeys(LogicalKeyboardKey.digit1, PhysicalKeyboardKey.digit1), 0x31);
      expect(VirtualKey.fromKeys(LogicalKeyboardKey.arrowLeft, PhysicalKeyboardKey.arrowLeft), 0x25);
      expect(VirtualKey.fromKeys(LogicalKeyboardKey.space, PhysicalKeyboardKey.space), 0x20);
      expect(VirtualKey.fromKeys(LogicalKeyboardKey.comma, PhysicalKeyboardKey.comma), 0xBC);
      expect(VirtualKey.fromKeys(LogicalKeyboardKey.f5, PhysicalKeyboardKey.f5), 0x74);
      expect(VirtualKey.fromKeys(LogicalKeyboardKey.numpad3, PhysicalKeyboardKey.numpad3), 0x63);
      // Layout-aware letters (AZERTY: the key at Q types A, and Windows calls it VK_A).
      expect(VirtualKey.fromKeys(LogicalKeyboardKey.keyA, PhysicalKeyboardKey.keyQ), 0x41);
      // AZERTY's unshifted top row types '&': the physical position gives VK_1, like Windows.
      expect(VirtualKey.fromKeys(LogicalKeyboardKey.ampersand, PhysicalKeyboardKey.digit1), 0x31);
      expect(VirtualKey.isModifierKey(VirtualKey.fromKeys(LogicalKeyboardKey.controlLeft, PhysicalKeyboardKey.controlLeft)!), isTrue);
      expect(VirtualKey.fromKeys(LogicalKeyboardKey.launchMail, PhysicalKeyboardKey.launchMail), isNull);
    });

    test('JSON round trip and shape', () {
      final combo = KeyCombo(_k('M'), _ctrl | _shift);
      final json = combo.toJson();
      expect(json['keyCode'], 0x4D);
      expect(json['modifiers'], 0x6);
      expect(KeyCombo.fromJson(jsonDecode(jsonEncode(json))), combo);
      expect({combo, KeyCombo(_k('M'), _shift | _ctrl)}.length, 1);
    });

    test('decoding rejects out-of-range key codes', () {
      expect(KeyCombo.fromJson({'keyCode': 300, 'modifiers': 2}), isNull);
      expect(KeyCombo.fromJson({'keyCode': 0, 'modifiers': 2}), isNull);
      expect(KeyCombo.fromJson({'keyCode': 'M', 'modifiers': 2}), isNull);
      expect(KeyCombo.fromJson('junk'), isNull);
    });
  });

  group('Shortcut catalog', () {
    test('app defaults follow the spec', () {
      final expected = <(ShortcutAction, String)>[
        (ShortcutAction.showHome, 'Ctrl+1'), (ShortcutAction.showFiles, 'Ctrl+2'), (ShortcutAction.showApps, 'Ctrl+3'),
        (ShortcutAction.showAlerts, 'Ctrl+4'), (ShortcutAction.showMirror, 'Ctrl+5'), (ShortcutAction.showSettings, 'Ctrl+6'),
        (ShortcutAction.openSettings, 'Ctrl+,'), (ShortcutAction.focusSearch, 'Ctrl+F'), (ShortcutAction.refreshView, 'Ctrl+R'),
        (ShortcutAction.toggleMirror, 'Ctrl+M'),
      ];
      for (final (action, display) in expected) {
        expect(ShortcutDefaults.combo(action)?.display(_w), display, reason: action.id);
      }
      const unassigned = [
        ShortcutAction.toggleWorkspace, ShortcutAction.toggleCamera, ShortcutAction.toggleCameraRecording,
        ShortcutAction.togglePcMode, ShortcutAction.toggleClipboardSync, ShortcutAction.toggleMount,
        ShortcutAction.takeScreenshot, ShortcutAction.togglePhoneScreenOff, ShortcutAction.toggleWifi,
        ShortcutAction.toggleMobileData, ShortcutAction.toggleBluetooth, ShortcutAction.toggleDoNotDisturb,
        ShortcutAction.cycleRinger, ShortcutAction.toggleLocation,
      ];
      for (final action in unassigned) {
        expect(ShortcutDefaults.combo(action), isNull, reason: action.id);
      }
    });

    test('mirror defaults cover navigation and stop', () {
      expect(ShortcutDefaults.combo(ShortcutAction.mirrorBack)?.display(_w), 'Ctrl+Alt+B');
      expect(ShortcutDefaults.combo(ShortcutAction.mirrorHome)?.display(_w), 'Ctrl+Alt+H');
      expect(ShortcutDefaults.combo(ShortcutAction.mirrorRecents)?.display(_w), 'Ctrl+Alt+R');
      expect(ShortcutDefaults.combo(ShortcutAction.mirrorStop)?.display(_w), 'Ctrl+Alt+F4');
      for (final a in [
        ShortcutAction.mirrorVolumeUp, ShortcutAction.mirrorVolumeDown, ShortcutAction.mirrorScreenOff,
        ShortcutAction.mirrorScreenshot, ShortcutAction.mirrorRotate,
      ]) {
        expect(ShortcutDefaults.combo(a), isNull, reason: a.id);
      }
    });

    test('every default is valid and conflict-free', () {
      ShortcutDefaults.combos.forEach((action, combo) {
        expect(ShortcutConflictChecker.validate(combo, action.scope), isNull, reason: action.id);
      });
      expect(ShortcutConflictChecker.allConflicts(ShortcutDefaults.combos), isEmpty);
    });

    test('every scope has actions and ids are unique (and the Mac ids)', () {
      for (final scope in ShortcutScope.values) {
        expect(ShortcutAction.inScope(scope), isNotEmpty);
      }
      expect(ShortcutAction.values.map((a) => a.id).toSet().length, ShortcutAction.values.length);
      expect(ShortcutAction.inScope(ShortcutScope.appActions), contains(ShortcutAction.cycleRinger));
      expect(ShortcutAction.inScope(ShortcutScope.appNavigation).length, 10);
      expect(ShortcutAction.inScope(ShortcutScope.appActions).length, 14);
      expect(ShortcutAction.inScope(ShortcutScope.mirrorMode).length, 9);
      expect(ShortcutAction.inScope(ShortcutScope.pcMode).length, 21);
      expect(ShortcutAction.fromId('nav.preferences'), ShortcutAction.openSettings);
      expect(ShortcutAction.fromId('action.qs.dnd'), ShortcutAction.toggleDoNotDisturb);
      expect(ShortcutAction.fromId('pc.appDrawer'), ShortcutAction.pcToggleAppDrawer);
      expect(ShortcutAction.fromId('nope'), isNull);
    });

    test('search matches title, keywords, scope and key names', () {
      expect(ShortcutAction.showFiles.matches('storage', null), isTrue);
      expect(ShortcutAction.showAlerts.matches('Notif', null), isTrue);
      expect(ShortcutAction.mirrorBack.matches('mirror back', null), isTrue);
      expect(ShortcutAction.pcBack.matches('mirror back', null), isFalse);
      expect(ShortcutAction.toggleMirror.matches('ctrl+m', KeyCombo(_k('M'), _ctrl), style: _w), isTrue);
      expect(ShortcutAction.toggleMirror.matches('⌘m', KeyCombo(_k('M'), _ctrl), style: _m), isTrue);
      expect(ShortcutAction.toggleCamera.matches('unassigned', null), isTrue);
      expect(ShortcutAction.toggleCamera.matches('  ', null), isTrue);
      expect(ShortcutAction.toggleMount.matches('explorer', null), isTrue);
    });

    test('toggle camera recording is an unassigned app action', () {
      const action = ShortcutAction.toggleCameraRecording;
      expect(action.id, 'action.cameraRecording');
      expect(ShortcutAction.fromId('action.cameraRecording'), action);
      expect(action.scope, ShortcutScope.appActions);
      expect(action.title, 'Toggle Camera Recording');
      expect(action.icon, 'fiber_manual_record');
      expect(ShortcutDefaults.combo(action), isNull);
      final actions = ShortcutAction.inScope(ShortcutScope.appActions);
      expect(actions[actions.indexOf(ShortcutAction.toggleCamera) + 1], action);
      expect(ShortcutAction.fromHotkeyId(action.hotkeyId), action);
      for (final q in ['record', 'camera recording', 'video', 'actions toggles', 'unassigned']) {
        expect(action.matches(q, null), isTrue, reason: q);
      }
      expect(action.matches('mirror', null), isFalse);
    });

    test('scope overlap is symmetric', () {
      for (final a in ShortcutScope.values) {
        expect(a.overlaps(a), isTrue);
        for (final b in ShortcutScope.values) {
          expect(a.overlaps(b), b.overlaps(a));
        }
      }
      expect(ShortcutScope.appNavigation.overlaps(ShortcutScope.appActions), isTrue);
      expect(ShortcutScope.pcMode.overlaps(ShortcutScope.appActions), isTrue);
      expect(ShortcutScope.mirrorMode.overlaps(ShortcutScope.pcMode), isFalse);
      expect(ShortcutScope.mirrorMode.overlaps(ShortcutScope.appNavigation), isFalse);
      expect(ShortcutScope.mirrorMode.usesSystemHotkeys, isTrue);
      expect(ShortcutScope.appActions.usesSystemHotkeys, isFalse);
      expect(ShortcutScope.mirrorMode.subtitle, 'Only while the Mirror window is in front');
    });
  });

  group('PC Mode defaults (HotkeyBindingsTests)', () {
    final original = <(ShortcutAction, int, String)>[
      (ShortcutAction.pcSnapLeft, 0x25, 'Ctrl+Alt+Left'),
      (ShortcutAction.pcSnapRight, 0x27, 'Ctrl+Alt+Right'),
      (ShortcutAction.pcMonocle, 0x26, 'Ctrl+Alt+Up'),
      (ShortcutAction.pcLayout1, 0x31, 'Ctrl+Alt+1'),
      (ShortcutAction.pcLayout2, 0x32, 'Ctrl+Alt+2'),
      (ShortcutAction.pcLayout3, 0x33, 'Ctrl+Alt+3'),
      (ShortcutAction.pcLayout4, 0x34, 'Ctrl+Alt+4'),
      (ShortcutAction.pcLayout5, 0x35, 'Ctrl+Alt+5'),
      (ShortcutAction.pcFocusNext, 0x4A, 'Ctrl+Alt+J'),
      (ShortcutAction.pcFocusPrevious, 0x4B, 'Ctrl+Alt+K'),
      (ShortcutAction.pcCloseWindow, 0x57, 'Ctrl+Alt+W'),
      (ShortcutAction.pcToggleAppDrawer, 0x20, 'Ctrl+Alt+Space'),
    ];

    test('the original twelve keep their keys', () {
      for (final (action, vk, display) in original) {
        final combo = ShortcutDefaults.combo(action);
        expect(combo?.vk, vk, reason: action.id);
        expect(combo?.modifiers.bits, 0x3, reason: action.id);
        expect(combo?.display(_w), display, reason: action.id);
        expect(action.scope, ShortcutScope.pcMode);
      }
    });

    test('they come first in the PC Mode scope', () {
      final pc = ShortcutAction.inScope(ShortcutScope.pcMode);
      expect(pc.take(12).toList(), original.map((e) => e.$1).toList());
      final defaults = ShortcutDefaults.combos.entries.where((e) => e.key.scope == ShortcutScope.pcMode);
      expect(defaults.length, 12);
      expect(defaults.map((e) => e.value).toSet().length, 12);
    });

    test('new PC Mode slots start unassigned', () {
      for (final a in [
        ShortcutAction.pcMinimizeWindow, ShortcutAction.pcBack, ShortcutAction.pcHome, ShortcutAction.pcOverview,
        ShortcutAction.pcQuickSettings, ShortcutAction.pcNotifications, ShortcutAction.pcScreenshot,
        ShortcutAction.pcScreenOff, ShortcutAction.pcStop,
      ]) {
        expect(a.scope, ShortcutScope.pcMode);
        expect(ShortcutDefaults.combo(a), isNull, reason: a.id);
      }
    });

    test('layout digits follow the switcher order', () {
      final layouts = [
        ShortcutAction.pcLayout1, ShortcutAction.pcLayout2, ShortcutAction.pcLayout3, ShortcutAction.pcLayout4,
        ShortcutAction.pcLayout5,
      ];
      expect(layouts.map((a) => a.pcLayoutIndex).toList(), [0, 1, 2, 3, 4]);
      for (var i = 0; i < pcLayoutLabels.length; i++) {
        expect(ShortcutAction.pcLayout(i)?.pcLayoutIndex, i);
      }
      expect(ShortcutAction.pcLayout1.title, 'Layout: 50/50');
      expect(ShortcutAction.pcLayout4.title, 'Layout: 2×2');
      expect(ShortcutAction.pcSnapLeft.pcLayoutIndex, isNull);
    });

    test('hotkey ids round trip', () {
      final seen = <int>{};
      for (final a in ShortcutAction.values) {
        expect(a.hotkeyId, isNot(0));
        expect(seen.add(a.hotkeyId), isTrue);
        expect(ShortcutAction.fromHotkeyId(a.hotkeyId), a);
      }
      expect(ShortcutAction.fromHotkeyId(0), isNull);
      expect(ShortcutAction.fromHotkeyId(ShortcutAction.values.length + 1), isNull);
    });
  });

  group('ShortcutConflictChecker', () {
    test('bare typing keys need a chord modifier', () {
      for (final scope in ShortcutScope.values) {
        expect(ShortcutConflictChecker.validate(KeyCombo(_k('A')), scope), ShortcutValidationError.needsModifier);
        expect(ShortcutConflictChecker.validate(KeyCombo(_k('A'), _shift), scope), ShortcutValidationError.needsModifier);
        expect(ShortcutConflictChecker.validate(const KeyCombo(VirtualKey.space), scope), ShortcutValidationError.needsModifier);
        expect(ShortcutConflictChecker.validate(const KeyCombo(VirtualKey.left), scope), ShortcutValidationError.needsModifier);
        expect(ShortcutConflictChecker.validate(KeyCombo(_k('A'), _alt), scope), isNull);
        // F-keys may stand alone.
        expect(ShortcutConflictChecker.validate(KeyCombo(VirtualKey.f(5)), scope), isNull);
        expect(ShortcutConflictChecker.validate(KeyCombo(VirtualKey.f(5), _shift), scope), isNull);
      }
    });

    test('modifier keys, unknown keys and reserved combos', () {
      expect(ShortcutConflictChecker.validate(const KeyCombo(0xA2, _ctrl), ShortcutScope.pcMode),
          ShortcutValidationError.modifierOnly);
      expect(ShortcutConflictChecker.validate(const KeyCombo(0xE7, _ctrl), ShortcutScope.pcMode),
          ShortcutValidationError.unsupportedKey);
      expect(ShortcutConflictChecker.validate(const KeyCombo(VirtualKey.tab, _alt), ShortcutScope.mirrorMode),
          ShortcutValidationError.reserved('the Windows app switcher'));
      expect(ShortcutConflictChecker.validate(KeyCombo(VirtualKey.delete, _ctrl | _alt), ShortcutScope.appActions),
          ShortcutValidationError.reserved('Windows Security'));
      // Win+key belongs to Windows.
      expect(ShortcutConflictChecker.validate(KeyCombo(_k('L'), _win), ShortcutScope.pcMode),
          ShortcutValidationError.reserved('Lock Screen'));
      expect(ShortcutConflictChecker.validate(KeyCombo(_k('S'), _win | _shift), ShortcutScope.pcMode)?.kind,
          ShortcutValidationKind.reserved);
      // Conduit's own keys only matter while Conduit is focused.
      expect(ShortcutConflictChecker.validate(KeyCombo(_k('C'), _ctrl), ShortcutScope.appActions),
          ShortcutValidationError.reserved('Copy'));
      expect(ShortcutConflictChecker.validate(KeyCombo(_k('Z'), _ctrl), ShortcutScope.appNavigation),
          ShortcutValidationError.reserved('Undo'));
      expect(ShortcutConflictChecker.validate(KeyCombo(_k('C'), _ctrl), ShortcutScope.mirrorMode), isNull);
      // Keypad keys work in every scope here (Windows has no menu-equivalent limit).
      expect(ShortcutConflictChecker.validate(const KeyCombo(0x61, _ctrl), ShortcutScope.appActions), isNull);
      expect(ShortcutValidationError.needsModifier.messageFor(_w), contains('Ctrl'));
      expect(ShortcutValidationError.needsModifier.messageFor(_m), contains('⌘'));
    });

    test('same and overlapping scopes collide', () {
      final ctrlM = KeyCombo(_k('M'), _ctrl);
      final bindings = {ShortcutAction.toggleMirror: ctrlM};
      expect(ShortcutConflictChecker.conflicts(ShortcutAction.toggleCamera, ctrlM, bindings), [ShortcutAction.toggleMirror]);
      expect(ShortcutConflictChecker.conflicts(ShortcutAction.showHome, ctrlM, bindings), [ShortcutAction.toggleMirror]);
      expect(ShortcutConflictChecker.conflicts(ShortcutAction.pcBack, ctrlM, bindings), [ShortcutAction.toggleMirror]);
      expect(ShortcutConflictChecker.conflicts(ShortcutAction.mirrorBack, ctrlM, bindings), isEmpty);
      expect(ShortcutConflictChecker.conflicts(ShortcutAction.toggleMirror, ctrlM, bindings), isEmpty);
    });

    test('Mirror and PC Mode may share combos', () {
      final combo = KeyCombo(_k('B'), _ctrlAlt);
      expect(ShortcutConflictChecker.allConflicts({ShortcutAction.mirrorBack: combo, ShortcutAction.pcBack: combo}), isEmpty);
    });

    test('allConflicts lists every party', () {
      final combo = KeyCombo(_k('K'), _ctrlAlt);
      final all = ShortcutConflictChecker.allConflicts({
        ShortcutAction.pcFocusPrevious: combo,
        ShortcutAction.pcBack: combo,
        ShortcutAction.showApps: combo,
        ShortcutAction.mirrorBack: combo,
      });
      expect(all[ShortcutAction.pcFocusPrevious], [ShortcutAction.showApps, ShortcutAction.pcBack]);
      expect(all[ShortcutAction.pcBack], [ShortcutAction.showApps, ShortcutAction.pcFocusPrevious]);
      expect(all[ShortcutAction.showApps], [ShortcutAction.pcFocusPrevious, ShortcutAction.pcBack]);
      expect(all[ShortcutAction.mirrorBack], isNull);
    });
  });

  group('ShortcutStore', () {
    late MemoryShortcutPersistence mem;
    setUp(() => mem = MemoryShortcutPersistence());

    Map<String, dynamic>? stored() {
      final v = mem.read(ShortcutStore.defaultsKey);
      return v == null ? null : jsonDecode(jsonEncode(v)) as Map<String, dynamic>;
    }

    final ctrlM = KeyCombo(_k('M'), _ctrl);

    test('fresh store uses defaults and writes nothing', () {
      final store = ShortcutStore(mem);
      expect(store.combo(ShortcutAction.toggleMirror), ctrlM);
      expect(store.combo(ShortcutAction.toggleCamera), isNull);
      expect(store.bindings, ShortcutDefaults.combos);
      expect(store.bindingsIn(ShortcutScope.mirrorMode).length, 4);
      expect(store.hasCustomizations, isFalse);
      expect(stored(), isNull);
    });

    test('assign persists only overrides', () {
      final store = ShortcutStore(mem);
      var changes = 0;
      store.addListener(() => changes++);
      final ctrlShiftK = KeyCombo(_k('K'), _ctrl | _shift);
      expect(store.assign(ctrlShiftK, ShortcutAction.toggleCamera), ShortcutAssignment.saved);
      expect(store.combo(ShortcutAction.toggleCamera), ctrlShiftK);
      expect(store.isCustomized(ShortcutAction.toggleCamera), isTrue);
      expect(changes, 1);

      final json = stored()!;
      expect(json['version'], 1);
      final bindings = json['bindings'] as Map<String, dynamic>;
      expect(bindings.length, 1);
      expect(bindings['action.camera']['keyCode'], 0x4B);
      expect(bindings['action.camera']['modifiers'], 0x6);

      final reloaded = ShortcutStore(mem);
      expect(reloaded.combo(ShortcutAction.toggleCamera), ctrlShiftK);
      expect(reloaded.combo(ShortcutAction.toggleMirror), ctrlM);
    });

    test('camera recording can be bound and conflicts with other app shortcuts', () {
      final store = ShortcutStore(mem);
      expect(store.combo(ShortcutAction.toggleCameraRecording), isNull);
      final combo = KeyCombo(_k('R'), _ctrl | _alt | _shift);
      expect(store.assign(combo, ShortcutAction.toggleCameraRecording), ShortcutAssignment.saved);
      expect(ShortcutStore(mem).combo(ShortcutAction.toggleCameraRecording), combo);
      expect((stored()!['bindings'] as Map)['action.cameraRecording'], isNotNull);
      expect(store.assign(ctrlM, ShortcutAction.toggleCameraRecording),
          ShortcutAssignment.conflict([ShortcutAction.toggleMirror]));
      expect(store.combo(ShortcutAction.toggleCameraRecording), combo);
    });

    test('assigning the default again removes the override', () {
      final store = ShortcutStore(mem);
      expect(store.assign(ctrlM, ShortcutAction.toggleMirror), ShortcutAssignment.unchanged);
      expect(store.assign(KeyCombo(_k('M'), _ctrl | _alt), ShortcutAction.toggleMirror), ShortcutAssignment.saved);
      expect(store.isCustomized(ShortcutAction.toggleMirror), isTrue);
      expect(store.assign(ctrlM, ShortcutAction.toggleMirror), ShortcutAssignment.saved);
      expect(store.isCustomized(ShortcutAction.toggleMirror), isFalse);
      expect(stored(), isNull);
    });

    test('invalid and conflicting assignments are not saved', () {
      final store = ShortcutStore(mem);
      expect(store.assign(KeyCombo(_k('A')), ShortcutAction.pcBack),
          ShortcutAssignment.invalid(ShortcutValidationError.needsModifier));
      expect(store.assign(KeyCombo(_k('C'), _ctrl), ShortcutAction.toggleCamera),
          ShortcutAssignment.invalid(ShortcutValidationError.reserved('Copy')));
      expect(store.assign(ctrlM, ShortcutAction.toggleCamera), ShortcutAssignment.conflict([ShortcutAction.toggleMirror]));
      expect(store.combo(ShortcutAction.toggleCamera), isNull);
      expect(store.hasCustomizations, isFalse);
    });

    test('reassign takes the combo and unassigns the others', () {
      final store = ShortcutStore(mem);
      expect(store.reassign(ctrlM, ShortcutAction.toggleCamera), ShortcutAssignment.saved);
      expect(store.combo(ShortcutAction.toggleCamera), ctrlM);
      expect(store.combo(ShortcutAction.toggleMirror), isNull);
      expect(store.overrides.containsKey(ShortcutAction.toggleMirror), isTrue);
      expect(store.overrides[ShortcutAction.toggleMirror], isNull);
      expect((stored()!['bindings'] as Map)['action.mirror']['unassigned'], isTrue);
      expect(ShortcutStore(mem).combo(ShortcutAction.toggleMirror), isNull);
      expect(store.reassign(ctrlM, ShortcutAction.toggleCamera), ShortcutAssignment.unchanged);
    });

    test('unassign, and unassigned actions have no binding', () {
      final store = ShortcutStore(mem);
      store.unassign(ShortcutAction.pcToggleAppDrawer);
      expect(store.combo(ShortcutAction.pcToggleAppDrawer), isNull);
      expect(store.bindings[ShortcutAction.pcToggleAppDrawer], isNull);
      expect(store.bindingsIn(ShortcutScope.pcMode).length, 11);
      // Unassigning an action that ships unassigned stores nothing.
      store.unassign(ShortcutAction.toggleCamera);
      expect(store.overrides.containsKey(ShortcutAction.toggleCamera), isFalse);
      // Its old combo is free again.
      expect(store.assign(const KeyCombo(VirtualKey.space, _ctrlAlt), ShortcutAction.pcOverview), ShortcutAssignment.saved);
    });

    test('reset action and reset all', () {
      final store = ShortcutStore(mem);
      store.unassign(ShortcutAction.toggleMirror);
      expect(store.assign(KeyCombo(VirtualKey.f(5)), ShortcutAction.mirrorScreenshot), ShortcutAssignment.saved);
      expect(store.assign(KeyCombo(VirtualKey.left, _ctrlAlt | _shift), ShortcutAction.pcSnapLeft), ShortcutAssignment.saved);

      store.reset(ShortcutAction.toggleMirror);
      expect(store.combo(ShortcutAction.toggleMirror), ctrlM);
      expect(store.isCustomized(ShortcutAction.toggleMirror), isFalse);
      expect(store.isCustomized(ShortcutAction.mirrorScreenshot), isTrue);

      var changes = 0;
      store.addListener(() => changes++);
      store.resetAll();
      expect(changes, 1);
      expect(store.hasCustomizations, isFalse);
      expect(store.bindings, ShortcutDefaults.combos);
      expect(stored(), isNull);
      store.resetAll();
      expect(changes, 1);
    });

    test('unknown ids survive and junk is ignored', () {
      mem.write(ShortcutStore.defaultsKey, jsonDecode('''
        {"version":1,"bindings":{
          "future.action":{"keyCode":70,"modifiers":3},
          "action.camera":{"keyCode":75,"modifiers":6},
          "action.mount":{"keyCode":999,"modifiers":2},
          "nav.home":{"unassigned":true}
        }}'''));
      final store = ShortcutStore(mem);
      expect(store.combo(ShortcutAction.toggleCamera), KeyCombo(_k('K'), _ctrl | _shift));
      expect(store.combo(ShortcutAction.toggleMount), isNull);
      expect(store.overrides.containsKey(ShortcutAction.toggleMount), isFalse);
      expect(store.combo(ShortcutAction.showHome), isNull);

      // A later change writes the unknown entry back untouched.
      expect(store.assign(KeyCombo(VirtualKey.f(6)), ShortcutAction.takeScreenshot), ShortcutAssignment.saved);
      final bindings = stored()!['bindings'] as Map<String, dynamic>;
      expect(bindings['future.action']['keyCode'], 70);
      expect(bindings['future.action']['modifiers'], 3);
      expect(bindings['action.screenshot'], isNotNull);
    });

    test('corrupt data falls back to defaults', () {
      mem.write(ShortcutStore.defaultsKey, 'not json');
      expect(ShortcutStore(mem).bindings, ShortcutDefaults.combos);
      mem.write(ShortcutStore.defaultsKey, 42);
      expect(ShortcutStore(mem).bindings, ShortcutDefaults.combos);
    });
  });
}
