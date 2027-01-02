import 'package:conduit_windows/bridge/conduit_api.dart';
import 'package:conduit_windows/features/settings/sections/shortcuts_section.dart';
import 'package:conduit_windows/features/settings/settings_page.dart';
import 'package:conduit_windows/shortcuts/keyboard_shortcuts.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

import '../../support/harness.dart';

Future<AppHarness> openEditor(WidgetTester t) async {
  final h = await pumpConduit(t);
  h.shell(t).openSettings(SettingsSectionId.shortcuts);
  await settle(t);
  return h;
}

/// Taps the chord of [title] to start recording.
Future<void> record(WidgetTester t, String title) async {
  final chip = find.bySemanticsLabel(RegExp('^${RegExp.escape(title)}: .*Change shortcut\$'));
  await t.ensureVisible(chip);
  await t.tap(chip);
  await settle(t, const Duration(milliseconds: 200));
}

Future<void> press(WidgetTester t, List<LogicalKeyboardKey> mods, LogicalKeyboardKey key) async {
  for (final m in mods) {
    await t.sendKeyDownEvent(m);
  }
  await t.sendKeyEvent(key);
  for (final m in mods.reversed) {
    await t.sendKeyUpEvent(m);
  }
  await settle(t);
}

const ctrl = LogicalKeyboardKey.controlLeft, alt = LogicalKeyboardKey.altLeft, shift = LogicalKeyboardKey.shiftLeft, win = LogicalKeyboardKey.metaLeft;

HotkeyBinding bindingOf(AppHarness h, String id) => effectiveHotkeys(h.env.currentSettings.shell.hotkeys).firstWhere((b) => b.actionId == id);

void main() {
  group('chords', () {
    test('normalize to the contract form', () {
      expect(normalizeChord('ctrl + alt + m'), 'Ctrl+Alt+M');
      expect(normalizeChord('Alt+Control+M'), 'Ctrl+Alt+M');
      expect(normalizeChord('shift+win+f5'), 'Win+Shift+F5');
      expect(normalizeChord('Ctrl+Escape'), 'Ctrl+Esc');
      expect(normalizeChord('Ctrl+Alt+Shift+,'), 'Ctrl+Alt+Shift+,');
      expect(normalizeChord('Ctrl+Page Up'), 'Ctrl+PgUp');
      expect(normalizeChord('Ctrl+Alt'), isNull);
      expect(normalizeChord('Ctrl+M+K'), isNull);
      expect(normalizeChord('Ctrl+Banana'), isNull);
      expect(normalizeChord(''), isNull);
      for (final b in defaultHotkeys) {
        expect(normalizeChord(b.chord), b.chord, reason: b.actionId);
      }
    });

    test('refuse what Windows or every app keeps, warn about what may fail', () {
      KeyCombo c(String s) => parseChord(s)!;
      expect(checkChord(c('Ctrl+Alt+Delete')).error, contains('Windows Security'));
      expect(checkChord(c('Alt+F4')).error, isNotNull);
      expect(checkChord(c('Ctrl+C')).error, contains('Copy'));
      expect(checkChord(c('Win+D')).error, isNull);
      expect(checkChord(c('Win+D')).warning, contains('Show Desktop'));
      expect(checkChord(c('Ctrl+J')).warning, contains('Other apps'));
      final ok = checkChord(c('Ctrl+Alt+Shift+M'));
      expect((ok.error, ok.warning), (null, null));
      expect(checkChord(const KeyCombo(0x4D)).error, contains('Add Ctrl, Alt or Win'));
    });

    test('conflicts between enabled actions only', () {
      const a = HotkeyBinding(actionId: 'search', chord: 'Ctrl+Alt+K');
      const b = HotkeyBinding(actionId: 'open.files', chord: 'alt+ctrl+k');
      const off = HotkeyBinding(actionId: 'open.apps', chord: 'Ctrl+Alt+K', enabled: false);
      expect(hotkeyConflicts([a, b, off]), {'search': ['open.files'], 'open.files': ['search']});
      expect(hotkeyConflicts(defaultHotkeys), isEmpty);
    });

    test('defaults cover open Conduit, mirror, send, search and every section', () {
      final ids = defaultHotkeys.map((b) => b.actionId).toSet();
      expect(ids, containsAll(['open.home', 'mirror.start', 'sendToPhone', 'search', 'open.files', 'open.apps', 'open.alerts', 'open.mirror', 'open.activity', 'open.settings']));
      expect(effectiveHotkeys(const []), defaultHotkeys);
      const foreign = HotkeyBinding(actionId: 'future.thing', chord: 'Ctrl+Alt+Shift+F');
      expect(effectiveHotkeys(const [foreign]).last, foreign);
    });
  });

  testWidgets('records a chord, saves it and the shell sends it to the host', (t) async {
    final h = await openEditor(t);
    await record(t, 'Mirror phone');
    expect(find.text('Press keys…'), findsOneWidget);
    await t.sendKeyDownEvent(ctrl);
    await t.sendKeyDownEvent(alt);
    await t.pump();
    expect(find.text('Ctrl+Alt+…'), findsOneWidget);
    await t.sendKeyEvent(LogicalKeyboardKey.keyJ);
    await t.sendKeyUpEvent(alt);
    await t.sendKeyUpEvent(ctrl);
    await settle(t);
    expect(bindingOf(h, 'mirror.start').chord, 'Ctrl+Alt+J');
    expect((await h.api.getSettings()).shell.hotkeys, isNotEmpty);
    expect(h.api.lastShellConfig!.hotkeys.firstWhere((b) => b.actionId == 'mirror.start').chord, 'Ctrl+Alt+J');
    expect(find.text('Ctrl+Alt+J'), findsOneWidget);
  });

  testWidgets('Esc cancels recording without saving', (t) async {
    final h = await openEditor(t);
    await record(t, 'Search Conduit');
    await press(t, const [], LogicalKeyboardKey.escape);
    expect(find.text('Press keys…'), findsNothing);
    expect(h.env.currentSettings.shell.hotkeys, isEmpty);
  });

  testWidgets('refuses a chord Windows keeps', (t) async {
    final h = await openEditor(t);
    await record(t, 'Open Conduit');
    await press(t, const [ctrl, alt], LogicalKeyboardKey.delete);
    expect(find.text('Windows keeps Ctrl+Alt+Delete for Windows Security. Pick another.'), findsOneWidget);
    expect(h.env.currentSettings.shell.hotkeys, isEmpty);
  });

  testWidgets('a conflict asks first; Use here moves the chord and turns the other action off', (t) async {
    final h = await openEditor(t);
    await record(t, 'Mirror phone');
    await press(t, const [ctrl, alt, shift], LogicalKeyboardKey.keyK);
    expect(find.text('Ctrl+Alt+Shift+K is already used by Search Conduit.'), findsOneWidget);
    expect(h.env.currentSettings.shell.hotkeys, isEmpty);
    await t.tap(find.bySemanticsLabel('Use here'));
    await settle(t);
    expect(bindingOf(h, 'mirror.start').chord, 'Ctrl+Alt+Shift+K');
    expect(bindingOf(h, 'search').enabled, isFalse);
    expect(hotkeyConflicts(effectiveHotkeys(h.env.currentSettings.shell.hotkeys)), isEmpty);
  });

  testWidgets('a chord the host cannot register stays visible with an honest reason', (t) async {
    final h = await openEditor(t);
    await record(t, 'Send to phone');
    await press(t, const [win], LogicalKeyboardKey.keyD);
    expect(bindingOf(h, 'sendToPhone').chord, 'Win+D');
    // The fake host refuses Win+D, like Windows does.
    expect((await h.api.shellInfo()).failedHotkeys, contains('sendToPhone'));
    expect(find.text('Windows or another app is already using Win+D. Choose another.'), findsOneWidget);
    expect(find.text('Win+D'), findsOneWidget);
  });

  testWidgets('saved conflicts are flagged; reset restores the defaults', (t) async {
    final h = await openEditor(t);
    await h.api.updateSettings(const SettingsPatch(shell: ShellSettingsPatch(hotkeys: [
      HotkeyBinding(actionId: 'search', chord: 'Ctrl+Alt+Shift+M'),
    ])));
    await settle(t);
    expect(find.textContaining('Same keys as'), findsNWidgets(2));
    await t.ensureVisible(find.bySemanticsLabel('Reset to defaults'));
    await t.tap(find.bySemanticsLabel('Reset to defaults'));
    await settle(t);
    expect((await h.api.getSettings()).shell.hotkeys, defaultHotkeys);
    expect(find.textContaining('Same keys as'), findsNothing);
  });

  testWidgets('turning an action off persists', (t) async {
    final h = await openEditor(t);
    final sw = find.bySemanticsLabel(RegExp('^Open Files shortcut'));
    await t.ensureVisible(sw);
    await t.tap(sw);
    await settle(t);
    expect(bindingOf(h, 'open.files').enabled, isFalse);
    expect(h.api.lastShellConfig!.hotkeys.firstWhere((b) => b.actionId == 'open.files').enabled, isFalse);
  });
}
