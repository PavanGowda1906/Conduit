// Port of ShortcutCoordinator.swift + HotkeyCenter.swift: runs every keyboard shortcut from
// [ShortcutStore].
// - App Navigation and Actions & Toggles: a HardwareKeyboard handler, so they work while the
//   Conduit window has keyboard focus (the Mac's menu key equivalents).
// - Mirror Mode and PC Mode: system hotkeys (RegisterHotKey via the Rust bridge), registered only
//   while one of the process ids given to [ShortcutDispatcher.setScopeForegroundPids] owns the
//   foreground window (polled every 250 ms, only while such a scope has pids). PC Mode wins when
//   both match, like the Mac.
// - Everything pauses while the Settings editor records a shortcut.
// Features fill in their actions with [ShortcutDispatcher.register]; an action nobody registered
// is a no-op and lets the key through. Key events are never logged.

import 'dart:async';
import 'dart:io' show Platform;

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

import '../src/rust/api/hotkeys.dart' as hk;
import 'keyboard_shortcuts.dart';
import 'shortcut_store.dart';

/// The system hotkey service (Rust in the app, a fake in tests).
abstract interface class SystemHotkeyBackend {
  /// false: nothing is registered and no failures are reported (non-Windows dev builds).
  bool get supported;

  /// Pressed hotkey ids.
  Stream<int> start();

  Future<bool> register(int id, int modifiers, int vk);

  Future<void> unregister(int id);

  /// Process id owning the foreground window; 0 when unknown.
  int foregroundPid();
}

class RustHotkeyBackend implements SystemHotkeyBackend {
  /// Windows: RegisterHotKey. Linux: X11 key grabs, which need an X display (XWayland counts).
  @override
  bool get supported => Platform.isWindows || (Platform.isLinux && (Platform.environment['DISPLAY'] ?? '').isNotEmpty);

  @override
  Stream<int> start() => hk.hotkeysStart();

  @override
  Future<bool> register(int id, int modifiers, int vk) => hk.hotkeyRegister(id: id, modifiers: modifiers, vk: vk);

  @override
  Future<void> unregister(int id) => hk.hotkeyUnregister(id: id);

  @override
  int foregroundPid() => hk.foregroundProcessId();
}

class ShortcutDispatcher extends ChangeNotifier {
  ShortcutDispatcher(this.store, {SystemHotkeyBackend? backend, this.pollInterval = const Duration(milliseconds: 250)})
      : backend = backend ?? RustHotkeyBackend() {
    store.addListener(_onStoreChanged);
  }

  final ShortcutStore store;
  final SystemHotkeyBackend backend;
  final Duration pollInterval;

  final Map<ShortcutAction, VoidCallback> _handlers = {};
  final Map<ShortcutScope, Set<int>> _scopePids = {};
  bool _started = false;
  bool _paused = false;
  ShortcutScope? _activeScope;
  Timer? _poll;
  StreamSubscription<int>? _pressed;

  /// What the last apply asked for, so a store change that leaves the active scope alone costs nothing.
  Map<ShortcutAction, KeyCombo> _wanted = const {};
  final Set<ShortcutAction> _registered = {};
  bool _applying = false;
  bool _dirty = false;

  /// Per scope: bound actions (with the combo tried) that did not register the last time that
  /// scope was active.
  final Map<ShortcutScope, Map<ShortcutAction, KeyCombo>> _failures = {};

  // MARK: Actions

  /// Sets what `action` does; returns a callback that removes it again (if still the current one).
  VoidCallback register(ShortcutAction action, VoidCallback handler) {
    _handlers[action] = handler;
    return () {
      if (identical(_handlers[action], handler)) _handlers.remove(action);
    };
  }

  bool isWired(ShortcutAction action) => _handlers.containsKey(action);

  /// Runs `action`; false when nothing is registered for it.
  bool perform(ShortcutAction action) {
    final h = _handlers[action];
    if (h == null) return false;
    h();
    return true;
  }

  // MARK: Lifecycle

  /// Starts the in-app key handler and, on Windows, the hotkey thread. Call once the window is ready.
  void start() {
    if (_started) return;
    _started = true;
    HardwareKeyboard.instance.addHandler(handleKeyEvent);
    if (backend.supported) {
      _pressed = backend.start().listen(_onHotkey, onError: (Object _) {});
    }
  }

  @override
  void dispose() {
    store.removeListener(_onStoreChanged);
    if (_started) HardwareKeyboard.instance.removeHandler(handleKeyEvent);
    _poll?.cancel();
    _pressed?.cancel();
    for (final a in _registered) {
      backend.unregister(a.hotkeyId);
    }
    _registered.clear();
    super.dispose();
  }

  // MARK: In-app scopes

  /// The HardwareKeyboard handler: true (handled) only when a wired app action ran.
  bool handleKeyEvent(KeyEvent event) {
    if (_paused || event is! KeyDownEvent) return false;
    final vk = VirtualKey.fromKeys(event.logicalKey, event.physicalKey);
    if (vk == null || VirtualKey.isModifierKey(vk)) return false;
    final kb = HardwareKeyboard.instance;
    final mods = ShortcutModifiers.fromPressed(
      control: kb.isControlPressed,
      alt: kb.isAltPressed,
      shift: kb.isShiftPressed,
      meta: kb.isMetaPressed,
    );
    return handleCombo(KeyCombo(vk, mods));
  }

  /// Performs the app-scope action bound to `combo`, if it is wired.
  bool handleCombo(KeyCombo combo) {
    if (_paused) return false;
    for (final a in ShortcutAction.values) {
      if (a.scope.usesSystemHotkeys || store.combo(a) != combo) continue;
      if (perform(a)) return true;
    }
    return false;
  }

  // MARK: System scopes

  bool get isPaused => _paused;

  /// Shortcut recording: unregisters every hotkey and ignores in-app keys until resumed.
  void setPaused(bool paused) {
    if (paused == _paused) return;
    _paused = paused;
    _apply();
  }

  ShortcutScope? get activeScope => _activeScope;

  /// The processes whose foreground window activates `scope` (Mirror Mode: the Mirror scrcpy pid;
  /// PC Mode: its scrcpy pid, plus Conduit's own while a taskbar or popover is in front). An
  /// empty set turns the scope off.
  void setScopeForegroundPids(ShortcutScope scope, Set<int> pids) {
    if (!scope.usesSystemHotkeys) return;
    final clean = pids.where((p) => p > 0).toSet();
    if (clean.isEmpty) {
      _scopePids.remove(scope);
    } else {
      _scopePids[scope] = clean;
    }
    if (_scopePids.isEmpty) {
      _poll?.cancel();
      _poll = null;
      _setActiveScope(null);
      return;
    }
    _poll ??= Timer.periodic(pollInterval, (_) => pollForeground());
    pollForeground();
  }

  /// One foreground check (the timer's tick).
  void pollForeground() => _setActiveScope(resolveScope(backend.foregroundPid()));

  ShortcutScope? resolveScope(int pid) {
    if (pid <= 0) return null;
    if (_scopePids[ShortcutScope.pcMode]?.contains(pid) ?? false) return ShortcutScope.pcMode;
    if (_scopePids[ShortcutScope.mirrorMode]?.contains(pid) ?? false) return ShortcutScope.mirrorMode;
    return null;
  }

  void _setActiveScope(ShortcutScope? scope) {
    if (scope == _activeScope) return;
    _activeScope = scope;
    _apply();
  }

  /// Bound Mirror / PC Mode actions whose current combo Windows (or another app) refused.
  Set<ShortcutAction> get unavailable {
    final out = <ShortcutAction>{};
    for (final list in _failures.values) {
      list.forEach((a, c) {
        if (store.combo(a) == c) out.add(a);
      });
    }
    return out;
  }

  void _onStoreChanged() {
    _apply();
    notifyListeners();
  }

  void _onHotkey(int id) {
    final action = ShortcutAction.fromHotkeyId(id);
    if (action == null || _paused || action.scope != _activeScope || !_registered.contains(action)) return;
    perform(action);
  }

  /// Registers exactly the active scope's bindings (none while paused). Serialized: a change
  /// during an apply runs one more pass afterwards.
  Future<void> _apply() async {
    if (_applying) {
      _dirty = true;
      return;
    }
    _applying = true;
    try {
      do {
        _dirty = false;
        await _applyOnce();
      } while (_dirty);
    } finally {
      _applying = false;
    }
  }

  Future<void> _applyOnce() async {
    final scope = _activeScope;
    final live = scope != null && !_paused && backend.supported;
    final wanted = live ? store.bindingsIn(scope) : const <ShortcutAction, KeyCombo>{};
    if (mapEquals(wanted, _wanted)) return;
    for (final a in _registered.toList()) {
      try {
        await backend.unregister(a.hotkeyId);
      } catch (_) {
        // Already gone.
      }
    }
    _registered.clear();
    _wanted = wanted;
    if (!live) return;
    final failed = <ShortcutAction, KeyCombo>{};
    // values order: when two actions share a combo the first one wins, every run.
    for (final a in ShortcutAction.values) {
      final c = wanted[a];
      if (c == null) continue;
      var ok = false;
      try {
        ok = await backend.register(a.hotkeyId, c.modifiers.bits, c.vk);
      } catch (_) {
        ok = false;
      }
      if (ok) {
        _registered.add(a);
      } else {
        failed[a] = c;
      }
    }
    if (!mapEquals(_failures[scope] ?? const {}, failed)) {
      _failures[scope] = failed;
      notifyListeners();
    }
  }
}
