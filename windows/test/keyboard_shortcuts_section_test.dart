// Settings > Keyboard Shortcuts driven with real key events (recording, Esc, Backspace, conflicts,
// Reassign, pause), plus the dispatcher's HardwareKeyboard path. Nothing here reaches Rust.

import 'package:conduit_windows/shortcuts/keyboard_shortcuts.dart';
import 'package:conduit_windows/shortcuts/shortcut_dispatcher.dart';
import 'package:conduit_windows/shortcuts/shortcut_store.dart';
import 'package:conduit_windows/theme/palette.dart';
import 'package:conduit_windows/theme/pixel_theme.dart';
import 'package:conduit_windows/ui/pixel/surfaces.dart';
import 'package:conduit_windows/ui/screens/settings/keyboard_shortcuts_section.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart' show MaterialApp;

class _NoHotkeys implements SystemHotkeyBackend {
  @override
  bool get supported => false;

  @override
  Stream<int> start() => const Stream.empty();

  @override
  Future<bool> register(int id, int modifiers, int vk) async => false;

  @override
  Future<void> unregister(int id) async {}

  @override
  int foregroundPid() => 0;
}

void main() {
  late ShortcutStore store;
  late ShortcutDispatcher d;

  setUp(() {
    store = ShortcutStore(MemoryShortcutPersistence());
    d = ShortcutDispatcher(store, backend: _NoHotkeys());
  });

  tearDown(() => d.dispose());

  /// The section at the Settings column width of the minimum 960 px window (960 - 2 * 28).
  Future<void> pump(WidgetTester tester, {double width = 904}) async {
    tester.view.physicalSize = Size(width, 9000);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(MaterialApp(
      builder: (context, child) => PixelTheme(palette: PixelPalette.pixelBlueDark, child: child!),
      home: SingleChildScrollView(child: KeyboardShortcutsSection(dispatcher: d)),
    ));
    await tester.pump();
  }

  Finder rowText(String title, String text) => find.descendant(
        of: find.ancestor(of: find.text(title), matching: find.byType(PixelGroupRow)),
        matching: find.text(text),
      );

  Future<void> chord(WidgetTester tester, List<LogicalKeyboardKey> mods, LogicalKeyboardKey key) async {
    for (final m in mods) {
      await tester.sendKeyDownEvent(m);
    }
    await tester.sendKeyEvent(key);
    for (final m in mods.reversed) {
      await tester.sendKeyUpEvent(m);
    }
    await tester.pumpAndSettle();
  }

  testWidgets('renders every scope at the minimum window width', (tester) async {
    await pump(tester);
    expect(find.text('KEYBOARD SHORTCUTS'), findsOneWidget);
    for (final s in ShortcutScope.values) {
      expect(find.text(s.title), findsOneWidget);
      expect(find.text(s.subtitle), findsWidgets);
    }
    expect(find.text('Ctrl+1'), findsOneWidget);
    expect(find.text('Ctrl+Alt+B'), findsOneWidget);
    expect(find.text('Ctrl+Alt+F4'), findsOneWidget);
    expect(tester.takeException(), isNull);
  });

  testWidgets('records a combo with real key events', (tester) async {
    await pump(tester);
    await tester.tap(rowText('Toggle Phone Camera', 'Unassigned'));
    await tester.pumpAndSettle();
    expect(d.isPaused, isTrue);
    expect(rowText('Toggle Phone Camera', 'Recording…'), findsOneWidget);

    await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
    await tester.pump();
    expect(rowText('Toggle Phone Camera', 'Ctrl+…'), findsOneWidget);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);

    await chord(tester, [LogicalKeyboardKey.controlLeft, LogicalKeyboardKey.shiftLeft], LogicalKeyboardKey.keyK);
    expect(store.combo(ShortcutAction.toggleCamera), KeyCombo(VirtualKey.letter('K'), ShortcutModifiers.ctrl | ShortcutModifiers.shift));
    expect(rowText('Toggle Phone Camera', 'Ctrl+Shift+K'), findsOneWidget);
    expect(d.isPaused, isFalse);
    expect(tester.takeException(), isNull);
  });

  testWidgets('Esc cancels, Backspace clears, a bare key stays in recording', (tester) async {
    await pump(tester);
    await tester.tap(rowText('Toggle Mirror', 'Ctrl+M'));
    await tester.pumpAndSettle();
    await chord(tester, [], LogicalKeyboardKey.keyA);
    expect(rowText('Toggle Mirror', 'Add Ctrl, Alt or Win to this key (F-keys work on their own)'), findsOneWidget);
    expect(d.isPaused, isTrue);
    await chord(tester, [], LogicalKeyboardKey.escape);
    expect(d.isPaused, isFalse);
    expect(store.combo(ShortcutAction.toggleMirror), KeyCombo(VirtualKey.letter('M'), ShortcutModifiers.ctrl));
    expect(rowText('Toggle Mirror', 'Ctrl+M'), findsOneWidget);

    await tester.tap(rowText('Toggle Mirror', 'Ctrl+M'));
    await tester.pumpAndSettle();
    await chord(tester, [], LogicalKeyboardKey.backspace);
    expect(store.combo(ShortcutAction.toggleMirror), isNull);
    expect(rowText('Toggle Mirror', 'Unassigned'), findsOneWidget);
    expect(d.isPaused, isFalse);
    // Customized: the reset button restores the default.
    await tester.tap(find.descendant(
      of: find.ancestor(of: find.text('Toggle Mirror'), matching: find.byType(PixelGroupRow)),
      matching: find.bySemanticsLabel('Restore default (Ctrl+M)'),
    ));
    await tester.pumpAndSettle();
    expect(store.combo(ShortcutAction.toggleMirror), KeyCombo(VirtualKey.letter('M'), ShortcutModifiers.ctrl));
  });

  testWidgets('a taken combo offers Reassign', (tester) async {
    await pump(tester);
    await tester.tap(rowText('Toggle Phone Camera', 'Unassigned'));
    await tester.pumpAndSettle();
    await chord(tester, [LogicalKeyboardKey.controlLeft], LogicalKeyboardKey.keyM);
    expect(d.isPaused, isFalse);
    expect(find.text('Ctrl+M is already used by Toggle Mirror (Actions & Toggles).'), findsOneWidget);
    expect(store.combo(ShortcutAction.toggleCamera), isNull);
    expect(tester.takeException(), isNull);
    await tester.tap(find.text('Reassign'));
    await tester.pumpAndSettle();
    expect(store.combo(ShortcutAction.toggleCamera), KeyCombo(VirtualKey.letter('M'), ShortcutModifiers.ctrl));
    expect(store.combo(ShortcutAction.toggleMirror), isNull);
    expect(find.textContaining('is already used by'), findsNothing);
  });

  testWidgets('clicking elsewhere or removing the section ends recording', (tester) async {
    await pump(tester);
    await tester.tap(rowText('Toggle Mirror', 'Ctrl+M'));
    await tester.pumpAndSettle();
    expect(d.isPaused, isTrue);
    await tester.tap(find.text('KEYBOARD SHORTCUTS'));
    await tester.pumpAndSettle();
    expect(d.isPaused, isFalse);
    expect(rowText('Toggle Mirror', 'Ctrl+M'), findsOneWidget);

    await tester.tap(rowText('Toggle Mirror', 'Ctrl+M'));
    await tester.pumpAndSettle();
    expect(d.isPaused, isTrue);
    await tester.pumpWidget(const SizedBox());
    expect(d.isPaused, isFalse);
  });

  testWidgets('search filters rows and shows the empty state', (tester) async {
    await pump(tester);
    await tester.enterText(find.byType(EditableText), 'ctrl+alt+j');
    await tester.pumpAndSettle();
    expect(find.text('Focus Next Window'), findsOneWidget);
    expect(find.text('Go to Home'), findsNothing);
    await tester.enterText(find.byType(EditableText), 'zzzz');
    await tester.pumpAndSettle();
    expect(find.text('No shortcuts match “zzzz”'), findsOneWidget);
  });

  testWidgets('the HardwareKeyboard path runs wired app actions', (tester) async {
    d.start();
    var home = 0;
    d.register(ShortcutAction.showHome, () => home++);
    await chord(tester, [LogicalKeyboardKey.controlLeft], LogicalKeyboardKey.digit1);
    expect(home, 1);
    await chord(tester, [LogicalKeyboardKey.controlLeft, LogicalKeyboardKey.shiftLeft], LogicalKeyboardKey.digit1);
    expect(home, 1);
    await chord(tester, [], LogicalKeyboardKey.digit1);
    expect(home, 1);
    d.setPaused(true);
    await chord(tester, [LogicalKeyboardKey.controlLeft], LogicalKeyboardKey.digit1);
    expect(home, 1);
  });
}
