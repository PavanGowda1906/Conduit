import 'package:conduit_windows/bridge/conduit_api.dart';
import 'package:conduit_windows/features/search/command_palette.dart';
import 'package:conduit_windows/features/search/commands.dart';
import 'package:conduit_windows/features/settings/sections/shortcuts_section.dart';
import 'package:conduit_windows/features/settings/settings_page.dart';
import 'package:conduit_windows/shell/conduit_shell.dart';
import 'package:conduit_windows/shell/sections.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart' hide ClipboardStatus;
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart' show TextField;

import '../../support/harness.dart';

/// Boots the app and mounts [CommandPaletteHost] below a [ShellNav] the way the shell will.
Future<AppHarness> pumpWithPalette(WidgetTester t, {String scenario = 'demo'}) async {
  final hooks = ShellHooks();
  final h = await pumpConduit(t, scenario: scenario, hooks: hooks);
  final shell = h.shell(t);
  Navigator.of(t.element(find.byType(ConduitShell))).overlay!.insert(OverlayEntry(
        builder: (_) => ShellNav(go: shell.go, openSettings: shell.openSettings, child: CommandPaletteHost(hooks: hooks, child: const SizedBox.shrink())),
      ));
  await t.pump();
  return h;
}

Future<void> ctrlK(WidgetTester t) async {
  await t.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
  await t.sendKeyEvent(LogicalKeyboardKey.keyK);
  await t.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
  await settle(t);
}

Finder get field => find.descendant(of: find.byType(CommandPalette), matching: find.byType(TextField));

Future<void> type(WidgetTester t, String text) async {
  await t.enterText(field, text);
  await settle(t, const Duration(milliseconds: 200));
}

Future<void> key(WidgetTester t, LogicalKeyboardKey k) async {
  await t.sendKeyEvent(k);
  await settle(t);
}

void main() {
  setUp(CommandPalette.recent.clear);

  group('fuzzy matching', () {
    test('substrings beat scattered letters, word starts beat the middle', () {
      expect(fuzzyTermScore('shct', 'Keyboard shortcuts'), isNotNull);
      expect(fuzzyTermScore('xyz', 'Keyboard shortcuts'), isNull);
      expect(fuzzyTermScore('short', 'Keyboard shortcuts')!, greaterThan(fuzzyTermScore('shct', 'Keyboard shortcuts')!));
      expect(fuzzyTermScore('files', 'Files')!, greaterThan(fuzzyTermScore('files', 'Send files')!));
    });

    test('every word must match; keywords count less than the title', () {
      PaletteCommand c(String title, [List<String> k = const []]) => PaletteCommand(id: title, title: title, group: CommandGroup.go, icon: 'home', keywords: k, run: () async {});
      expect(commandScore('wall style', c('Wallpaper & Style')), isNotNull);
      expect(commandScore('wall nope', c('Wallpaper & Style')), isNull);
      expect(commandScore('theme', c('Wallpaper & Style', ['theme'])), isNotNull);
      final groups = searchCommands([c('Theme', []), c('Wallpaper & Style', ['theme'])], 'theme');
      expect(groups.single.$2.map((x) => x.title), ['Theme', 'Wallpaper & Style']);
    });
  });

  testWidgets('Ctrl+K opens the palette; typing filters; Enter jumps to a settings section', (t) async {
    final h = await pumpWithPalette(t);
    await ctrlK(t);
    expect(CommandPalette.isOpen, isTrue);
    expect(find.text('Go to'), findsOneWidget);
    expect(find.text('Search sections, settings and actions'), findsOneWidget);
    await type(t, 'shortc');
    expect(find.text('Go to'), findsNothing);
    await key(t, LogicalKeyboardKey.enter);
    expect(CommandPalette.isOpen, isFalse);
    expect(h.shell(t).section, ShellSection.settings);
    expect(t.state<SettingsPageState>(find.byType(SettingsPage)).selected, SettingsSectionId.shortcuts);
    expect(find.byType(ShortcutsSection), findsOneWidget);
  });

  testWidgets('arrows move the selection and Enter runs it; Esc closes without running', (t) async {
    final h = await pumpWithPalette(t);
    await ctrlK(t);
    await type(t, 'files');
    // Best match first: Go to Files, then Settings > Files.
    await key(t, LogicalKeyboardKey.arrowDown);
    await key(t, LogicalKeyboardKey.arrowUp);
    await key(t, LogicalKeyboardKey.enter);
    expect(h.shell(t).section, ShellSection.files);

    await ctrlK(t);
    await type(t, 'alerts');
    await key(t, LogicalKeyboardKey.escape);
    expect(CommandPalette.isOpen, isFalse);
    expect(h.shell(t).section, ShellSection.files);
  });

  testWidgets('actions run through the contract and become recent', (t) async {
    final h = await pumpWithPalette(t);
    await ctrlK(t);
    await type(t, 'test alert');
    await key(t, LogicalKeyboardKey.enter);
    expect(h.api.calls, contains('sendTestAlert'));
    expect(h.env.messages.current?.text, 'Test alert sent');
    await ctrlK(t);
    expect(find.text('Recent'), findsOneWidget);
    expect(CommandPalette.recent.first, 'action.testAlert');
    await key(t, LogicalKeyboardKey.escape);
  });

  testWidgets('switching the look from the palette persists', (t) async {
    final h = await pumpWithPalette(t);
    await ctrlK(t);
    await type(t, 'liquid glass');
    await key(t, LogicalKeyboardKey.enter);
    expect((await h.api.getSettings()).appearance.look, AppLook.liquidGlass);
  });

  testWidgets('phone actions say why they cannot run while offline', (t) async {
    final h = await pumpWithPalette(t, scenario: 'disconnected');
    await ctrlK(t);
    await type(t, 'test alert');
    expect(find.text('Needs a connected phone'), findsOneWidget);
    await key(t, LogicalKeyboardKey.enter);
    expect(h.api.calls, isNot(contains('sendTestAlert')));
    expect(CommandPalette.isOpen, isTrue);
    await key(t, LogicalKeyboardKey.escape);
  });

  testWidgets('rows are labelled for Narrator with group and shortcut', (t) async {
    final s = t.ensureSemantics();
    await pumpWithPalette(t);
    await ctrlK(t);
    await type(t, 'apps');
    expect(find.bySemanticsLabel('Apps, Go to, Ctrl+3'), findsOneWidget);
    expect(find.bySemanticsLabel(RegExp(r'^\d+ results$')), findsOneWidget);
    await key(t, LogicalKeyboardKey.escape);
    s.dispose();
  });

  group('goldens', () {
    for (final (name, look) in [('pixel', AppLook.pixel), ('glass', AppLook.liquidGlass)]) {
      testWidgets('command palette over Home, $name', (t) async {
        final h = await pumpWithPalette(t);
        await h.api.updateSettings(SettingsPatch(appearance: AppearanceSettingsPatch(look: look)));
        await settle(t);
        await ctrlK(t);
        await type(t, 'mi');
        await expectLater(find.byType(Navigator).first, matchesGoldenFile('goldens/palette_${name}_1280.png'));
        await key(t, LogicalKeyboardKey.escape);
      });

      testWidgets('shortcut editor, $name', (t) async {
        final h = await pumpConduit(t);
        await h.api.updateSettings(SettingsPatch(appearance: AppearanceSettingsPatch(look: look)));
        // One chord Windows refuses (the fake reports Win+D as taken) so the failure state is in the image.
        await h.api.updateSettings(SettingsPatch(shell: ShellSettingsPatch(hotkeys: [
          for (final b in defaultHotkeys) b.actionId == 'sendToPhone' ? HotkeyBinding(actionId: b.actionId, chord: 'Win+D') : b,
        ])));
        h.shell(t).openSettings(SettingsSectionId.shortcuts);
        await settle(t);
        await expectLater(find.byType(ConduitShell), matchesGoldenFile('goldens/shortcuts_${name}_1280.png'));
      });
    }
  });
}
