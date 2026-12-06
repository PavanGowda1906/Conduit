// ShortcutDispatcher with a fake hotkey backend: in-app dispatch, scoped system hotkeys, pause,
// failures and foreground polling (the Mac's ShortcutCoordinator / HotkeyCenter behaviour).

import 'dart:async';

import 'package:conduit_windows/shortcuts/keyboard_shortcuts.dart';
import 'package:conduit_windows/shortcuts/shortcut_dispatcher.dart';
import 'package:conduit_windows/shortcuts/shortcut_store.dart';
import 'package:flutter_test/flutter_test.dart';

class _FakeBackend implements SystemHotkeyBackend {
  final pressed = StreamController<int>.broadcast();
  final Map<int, (int, int)> registered = {};
  final Set<(int, int)> refused = {};
  int foreground = 0;
  int registerCalls = 0;

  @override
  bool supported = true;

  @override
  Stream<int> start() => pressed.stream;

  @override
  Future<bool> register(int id, int modifiers, int vk) async {
    registerCalls++;
    if (refused.contains((modifiers, vk))) return false;
    registered[id] = (modifiers, vk);
    return true;
  }

  @override
  Future<void> unregister(int id) async => registered.remove(id);

  @override
  int foregroundPid() => foreground;
}

Future<void> _settle() => Future<void>.delayed(Duration.zero);

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  late _FakeBackend backend;
  late ShortcutStore store;
  late ShortcutDispatcher d;

  setUp(() {
    backend = _FakeBackend();
    store = ShortcutStore(MemoryShortcutPersistence());
    d = ShortcutDispatcher(store, backend: backend, pollInterval: const Duration(hours: 1));
    d.start();
  });

  tearDown(() => d.dispose());

  test('app combos run wired actions only', () {
    var home = 0;
    final off = d.register(ShortcutAction.showHome, () => home++);
    final ctrl1 = KeyCombo(VirtualKey.digit(1), ShortcutModifiers.ctrl);
    expect(d.handleCombo(ctrl1), isTrue);
    expect(home, 1);
    // Unwired default (Ctrl+F) lets the key through.
    expect(d.handleCombo(KeyCombo(VirtualKey.letter('F'), ShortcutModifiers.ctrl)), isFalse);
    // System-scope combos never fire in-app.
    expect(d.handleCombo(KeyCombo(VirtualKey.letter('B'), ShortcutModifiers.ctrlAlt)), isFalse);
    d.setPaused(true);
    expect(d.handleCombo(ctrl1), isFalse);
    d.setPaused(false);
    off();
    expect(d.handleCombo(ctrl1), isFalse);
    expect(home, 1);
  });

  test('rebinding moves the in-app action', () {
    var home = 0;
    d.register(ShortcutAction.showHome, () => home++);
    store.assign(KeyCombo(VirtualKey.f(2)), ShortcutAction.showHome);
    expect(d.handleCombo(KeyCombo(VirtualKey.digit(1), ShortcutModifiers.ctrl)), isFalse);
    expect(d.handleCombo(KeyCombo(VirtualKey.f(2))), isTrue);
    expect(home, 1);
  });

  test('system hotkeys follow the foreground process', () async {
    var back = 0;
    d.register(ShortcutAction.mirrorBack, () => back++);
    d.setScopeForegroundPids(ShortcutScope.mirrorMode, {4242});
    await _settle();
    expect(d.activeScope, isNull);
    expect(backend.registered, isEmpty);

    backend.foreground = 4242;
    d.pollForeground();
    await _settle();
    expect(d.activeScope, ShortcutScope.mirrorMode);
    expect(backend.registered.length, 4);
    expect(backend.registered[ShortcutAction.mirrorBack.hotkeyId], (0x3, 0x42));

    backend.pressed.add(ShortcutAction.mirrorBack.hotkeyId);
    // A PC Mode id while Mirror is active is ignored.
    backend.pressed.add(ShortcutAction.pcSnapLeft.hotkeyId);
    await _settle();
    expect(back, 1);

    backend.foreground = 1;
    d.pollForeground();
    await _settle();
    expect(d.activeScope, isNull);
    expect(backend.registered, isEmpty);
  });

  test('PC Mode wins, pause unregisters, clearing pids turns it off', () async {
    d.setScopeForegroundPids(ShortcutScope.mirrorMode, {7});
    backend.foreground = 7;
    d.setScopeForegroundPids(ShortcutScope.pcMode, {7});
    await _settle();
    expect(d.activeScope, ShortcutScope.pcMode);
    expect(backend.registered.length, 12);

    d.setPaused(true);
    await _settle();
    expect(backend.registered, isEmpty);
    d.setPaused(false);
    await _settle();
    expect(backend.registered.length, 12);

    // A store change outside the active scope re-registers nothing.
    final calls = backend.registerCalls;
    store.assign(KeyCombo(VirtualKey.letter('V'), ShortcutModifiers.ctrlAlt), ShortcutAction.mirrorVolumeUp);
    await _settle();
    expect(backend.registerCalls, calls);

    d.setScopeForegroundPids(ShortcutScope.pcMode, {});
    d.setScopeForegroundPids(ShortcutScope.mirrorMode, {});
    await _settle();
    expect(d.activeScope, isNull);
    expect(backend.registered, isEmpty);
  });

  test('refused combos are reported until rebound', () async {
    backend.refused.add((0x3, VirtualKey.space));
    var notes = 0;
    d.addListener(() => notes++);
    backend.foreground = 9;
    d.setScopeForegroundPids(ShortcutScope.pcMode, {9});
    await _settle();
    expect(d.unavailable, {ShortcutAction.pcToggleAppDrawer});
    expect(notes, greaterThan(0));
    store.assign(KeyCombo(VirtualKey.letter('D'), ShortcutModifiers.ctrlAlt), ShortcutAction.pcToggleAppDrawer);
    await _settle();
    expect(d.unavailable, isEmpty);
  });

  test('unsupported platforms register nothing and report no failures', () async {
    backend.supported = false;
    backend.refused.add((0x3, VirtualKey.space));
    backend.foreground = 9;
    d.setScopeForegroundPids(ShortcutScope.pcMode, {9});
    await _settle();
    expect(backend.registered, isEmpty);
    expect(d.unavailable, isEmpty);
  });
}
