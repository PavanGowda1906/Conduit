// Port of PcModeTilingController.swift: turns a layout choice into one batched `task resize`
// call, re-tiles when windows open or close (Auto-Tile), retries an ignored resize once after
// `task resizeable <id> 2`, and drops to Floating when the user drags a tiled window. Shell work
// goes through the PcModeController's action chain. The PC-side window placement (scrcpy window,
// taskbar) is Win32 and lives in the taskbar controller; this tiles the Android windows inside it.

import 'dart:math' as math;

import 'package:flutter/foundation.dart';

import '../app/settings_store.dart';
import 'pc_mode_taskbar_core.dart';
import 'phone_tasks.dart';
import 'tile_engine.dart';

/// What the tiler needs from the PC Mode session (PcModeController in the app; a fake in tests).
abstract interface class TilingSession {
  /// Width, height and dpi of the running display, or null.
  ({int width, int height, int dpi})? get displayGeometry;
  void focus(PhoneTask window);
  void resize(List<({int taskId, PixelRect bounds})> entries, {void Function(bool ok)? completion});
  void makeResizeable(int taskId, {void Function(bool ok)? completion});
}

class _Entry {
  _Entry(this.taskId, this.target, this.before, {this.isResend = false});
  final int taskId;
  final PixelRect target;
  final PixelRect before;
  final bool isResend;
}

class PcModeTilingController extends ChangeNotifier {
  PcModeTilingController(this.session, this.settings, {DateTime Function()? clock}) : _now = clock ?? DateTime.now {
    _autoTile = settings.value<bool>(autoTileKey, true);
  }

  static const autoTileKey = 'conduit.pcMode.autoTile';

  /// How long a taskbar focus counts before a poll confirms it.
  static const pendingFocusLifetime = Duration(seconds: 3);
  static const retryLifetime = Duration(seconds: 6);

  final TilingSession session;
  final SettingsStore settings;
  final DateTime Function() _now;

  /// Null is Floating.
  TileLayout? layout;

  late bool _autoTile;

  /// Re-tile when a window opens or closes while a layout is active.
  bool get autoTile => _autoTile;
  set autoTile(bool v) {
    if (v == _autoTile) return;
    _autoTile = v;
    settings.setValue(autoTileKey, v);
    notifyListeners();
  }

  TileTracker _tracker = TileTracker();
  List<PhoneTask> _windows = const [];
  Set<int> _knownIds = {};
  Set<int> _visibleIds = {};
  bool _hasPolled = false;
  List<int> _tiledIds = [];
  ({int taskId, DateTime until})? _pendingFocus;
  final Map<int, DateTime> _retryDeadlines = {};
  final Map<int, PixelRect> _restoreFrames = {};
  bool _inFlight = false;
  List<_Entry> _queued = [];
  int _generation = 0;

  // MARK: Layouts

  /// Tiles the current windows in focus order: `master` (or the focused window) gets the first slot.
  void apply(TileLayout l, {int? master}) {
    final area = _area();
    if (area == null) return;
    layout = l;
    final ordered = _orderedWindows(master);
    final frames = TileEngine.frames(l, ordered.length, area, _gap());
    final entries = [for (var i = 0; i < math.min(ordered.length, frames.length); i++) _Entry(ordered[i].taskId, frames[i], ordered[i].bounds)];
    _tiledIds = entries.map((e) => e.taskId).toList();
    for (final id in _windows.map((w) => w.taskId).toSet().difference(_tiledIds.toSet())) {
      _tracker.forget(id);
    }
    _send(entries, replacingQueue: true);
    notifyListeners();
  }

  /// Clicking the active layout again turns tiling off.
  void toggle(TileLayout l) => layout == l ? setFloating() : apply(l);

  void setFloating() {
    _queued = [];
    _tracker.forgetAll();
    if (layout == null && _tiledIds.isEmpty) return;
    layout = null;
    _tiledIds = [];
    notifyListeners();
  }

  /// Floating, with `window` moved to the left or right half.
  void snap(TileSnap side, PhoneTask window) {
    final area = _area();
    final frame = area == null ? null : TileEngine.snap(side, area, _gap());
    if (frame == null) return;
    setFloating();
    _send([_Entry(window.taskId, frame, window.bounds)], replacingQueue: false);
  }

  /// `window` fills the display.
  bool isMaximized(PhoneTask window) {
    final area = _area();
    return area != null && TileEngine.isMaximized(window.bounds, area);
  }

  /// Floating, with `window` filling the display. Restore Size puts it back.
  void maximize(PhoneTask window) {
    final area = _area();
    if (area == null || TileEngine.isMaximized(window.bounds, area)) return;
    _restoreFrames[window.taskId] = window.bounds;
    setFloating();
    _send([_Entry(window.taskId, area, window.bounds)], replacingQueue: false);
  }

  /// Floating, with a maximized `window` back at its frame from before Maximize (or the phone's
  /// default window size, centred).
  void restoreSize(PhoneTask window) {
    final area = _area();
    if (area == null) return;
    var saved = _restoreFrames.remove(window.taskId);
    if (saved != null && TileEngine.isMaximized(saved, area)) saved = null;
    final frame = saved ?? TileEngine.restoredFrame(area);
    if (frame == null) return;
    setFloating();
    _send([_Entry(window.taskId, frame, window.bounds)], replacingQueue: false);
  }

  void toggleMaximize(PhoneTask window) => isMaximized(window) ? restoreSize(window) : maximize(window);

  /// Focuses `window` and fills the display with every window, that one on top.
  void monocle(PhoneTask window) {
    noteFocused(window.taskId);
    session.focus(window);
    apply(TileLayout.monocle, master: window.taskId);
  }

  /// Where a window opened from the taskbar should appear: the master slot of the active layout
  /// (Auto-Tile then moves the others), or null for the phone's cascade.
  PixelRect? slotForNewWindow() {
    final l = layout, area = _area();
    if (l == null || !_autoTile || area == null) return null;
    final count = _windows.where((w) => w.isVisible && !_tracker.givenUp.contains(w.taskId)).length + 1;
    final frames = TileEngine.frames(l, count, area, _gap());
    return frames.isEmpty ? null : frames.first;
  }

  /// The taskbar focused `taskId`: it takes the master slot of the next layout until a poll
  /// reports the phone's focus.
  void noteFocused(int taskId) => _pendingFocus = (taskId: taskId, until: _now().add(pendingFocusLifetime));

  /// The session ended: forget everything.
  void reset() {
    _generation++;
    final hadLayout = layout != null;
    layout = null;
    _tracker = TileTracker();
    _windows = const [];
    _knownIds = {};
    _visibleIds = {};
    _hasPolled = false;
    _tiledIds = [];
    _pendingFocus = null;
    _retryDeadlines.clear();
    _restoreFrames.clear();
    _inFlight = false;
    _queued = [];
    if (hadLayout) notifyListeners();
  }

  // MARK: Polls

  /// Every poll of the PC Mode display (PcModeController.onWindowsChanged).
  void windowsChanged(List<PhoneTask> polled, DateTime pollStartedAt) {
    if (session.displayGeometry == null) return;
    final previousVisible = _visibleIds;
    final firstPoll = !_hasPolled;
    _hasPolled = true;
    _windows = polled;
    _knownIds = polled.map((w) => w.taskId).toSet();
    _visibleIds = polled.where((w) => w.isVisible).map((w) => w.taskId).toSet();
    _restoreFrames.removeWhere((id, _) => !_knownIds.contains(id));
    final pending = _pendingFocus;
    if (pending != null &&
        (pending.until.isBefore(_now()) || !_knownIds.contains(pending.taskId) || TaskbarItems.focusedWindow(polled)?.taskId == pending.taskId)) {
      _pendingFocus = null;
    }

    for (final action in _tracker.evaluate(polled, pollStartedAt)) {
      switch (action.kind) {
        case 'retry':
          _retry(action.taskId);
        case 'resend':
          _resend(action.taskId);
        case 'giveUp':
          // Stays floating; later layouts skip it.
          break;
        case 'moved':
          setFloating();
      }
    }
    _expireRetries();

    final l = layout;
    if (l == null || !_autoTile || firstPoll) return;
    // A window that opened or came back from minimized takes the master slot; one that closed or
    // was minimized leaves its slot to the others.
    final appeared = polled.where((w) => w.isVisible && !previousVisible.contains(w.taskId) && !_tracker.givenUp.contains(w.taskId)).firstOrNull;
    if (appeared != null) {
      apply(l, master: appeared.taskId);
    } else if (_tiledIds.any((id) => !_visibleIds.contains(id))) {
      apply(l);
    }
  }

  // MARK: Sending

  /// One batch at a time, so each batch's completion time is known. A newer layout replaces a
  /// queued one; a retry or snap joins it.
  void _send(List<_Entry> entries, {required bool replacingQueue}) {
    if (entries.isEmpty) return;
    if (_inFlight) {
      if (replacingQueue) {
        _queued = entries;
      } else {
        final ids = entries.map((e) => e.taskId).toSet();
        _queued = [..._queued.where((e) => !ids.contains(e.taskId)), ...entries];
      }
      return;
    }
    _inFlight = true;
    for (final e in entries) {
      _tracker.forget(e.taskId);
    }
    final generation = _generation;
    session.resize([for (final e in entries) (taskId: e.taskId, bounds: e.target)], completion: (ok) {
      if (generation != _generation) return;
      final finishedAt = _now();
      if (ok) {
        for (final e in entries) {
          _tracker.recordSent(e.taskId, target: e.target, before: e.before, sentAt: finishedAt, isResend: e.isResend);
        }
      }
      _inFlight = false;
      final next = _queued;
      _queued = [];
      _send(next, replacingQueue: true);
    });
  }

  /// The task kept its bounds: mark it resizeable, then resend its frame once. A retry that can't
  /// be sent, or isn't resent within `retryLifetime`, gives the window up.
  void _retry(int taskId) {
    final state = _tracker.stateOf(taskId);
    final window = _windows.where((w) => w.taskId == taskId).firstOrNull;
    if (state is! TileRetryPending || window == null) return;
    final target = state.target;
    _retryDeadlines[taskId] = _now().add(retryLifetime);
    final generation = _generation;
    session.makeResizeable(taskId, completion: (ok) {
      if (generation != _generation || _tracker.stateOf(taskId) != TileRetryPending(target)) return;
      _retryDeadlines.remove(taskId);
      if (!ok) return _tracker.giveUp(taskId);
      _send([_Entry(taskId, target, window.bounds)], replacingQueue: false);
    });
  }

  /// The window took the frame's size at another position: send the same frame once more.
  void _resend(int taskId) {
    final state = _tracker.stateOf(taskId);
    final window = _windows.where((w) => w.taskId == taskId).firstOrNull;
    if (state is! TileRetryPending || window == null) return;
    _send([_Entry(taskId, state.target, window.bounds, isResend: true)], replacingQueue: false);
  }

  void _expireRetries() {
    if (_retryDeadlines.isEmpty) return;
    final now = _now();
    for (final e in _retryDeadlines.entries.toList()) {
      if (e.value.isBefore(now) || !_knownIds.contains(e.key)) {
        _retryDeadlines.remove(e.key);
        if (_tracker.stateOf(e.key) is TileRetryPending) _tracker.giveUp(e.key);
      }
    }
  }

  // MARK: Geometry

  /// The whole display (G5: tiles use 100% of it).
  PixelRect? _area() {
    final d = session.displayGeometry;
    return d == null ? null : PixelRect.of(0, 0, d.width, d.height);
  }

  int _gap() => TileEngine.gap(session.displayGeometry?.dpi ?? 160);

  /// Visible windows in focus order, without the ones whose resize was ignored twice.
  List<PhoneTask> _orderedWindows(int? master) {
    final focusing = master ?? _pendingFocus?.taskId;
    final list = _windows.where((w) => (w.isVisible || w.taskId == focusing) && !_tracker.givenUp.contains(w.taskId)).toList();
    final first = master ?? _pendingFocus?.taskId ?? TaskbarItems.focusedWindow(list)?.taskId;
    if (first != null) {
      final i = list.indexWhere((w) => w.taskId == first);
      if (i > 0) list.insert(0, list.removeAt(i));
    }
    return list;
  }
}
