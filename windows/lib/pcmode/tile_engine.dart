// Port of Helpers/TileEngine.swift: pure PC Mode tiling. Layout frames in Android display pixels
// and the bookkeeping that tells an applied resize from an ignored one or a user drag. No I/O;
// `PcModeTilingController` sends the frames as one batched `cmd activity task resize` call (G4).

import 'dart:math' as math;

import 'phone_shell_command.dart';
import 'phone_tasks.dart';

/// The taskbar's tiling layouts, in switcher order. Null (no layout) is Floating.
enum TileLayout {
  split50('50/50', '50/50 Split'),
  split60('60/40', '60/40 Split'),
  masterStack('Master+Stack', 'Master + Stack'),
  grid2x2('2×2', '2 × 2 Grid'),
  monocle('Monocle', 'Monocle');

  const TileLayout(this.shortLabel, this.title);
  final String shortLabel;

  /// Tooltip / accessibility name.
  final String title;

  /// Most windows the layout places. Windows past it are left where they are.
  int get capacity => switch (this) {
        split50 || split60 => 2,
        masterStack => 1 + TileEngine.maxStack,
        grid2x2 => 4,
        monocle => PhoneShellCommand.maxResizeBatch,
      };

  static TileLayout? fromName(Object? name) {
    for (final l in values) {
      if (l.name == name) return l;
    }
    return null;
  }
}

/// Half-screen snaps from the taskbar's context menu and hotkeys.
enum TileSnap { left, right }

abstract final class TileEngine {
  /// Windows stacked on the right of Master+Stack.
  static const maxStack = 15;

  /// 6 dp between tiles: `round(6 * dpi / 160)` px.
  static int gap(int dpi) => (6.0 * math.max(dpi, 0) / 160.0).round();

  /// Frames for the first `count` windows in focus order (master first). Edges are integers that
  /// cover `area` exactly: tiles touch the area's borders and are `gap` px apart, with no seams.
  static List<PixelRect> frames(TileLayout layout, int count, PixelRect area, int gap) {
    final n = math.min(math.min(math.max(count, 0), layout.capacity), PhoneShellCommand.maxResizeBatch);
    if (n <= 0) return const [];
    final g = math.max(gap, 0);
    if (layout == TileLayout.monocle) return List.filled(n, area);
    if (n == 1) return [area];
    switch (layout) {
      case TileLayout.split50:
        return _columns(area, const [1, 1], g);
      case TileLayout.split60:
        return _columns(area, const [3, 2], g);
      case TileLayout.masterStack:
        final halves = _columns(area, const [1, 1], g);
        if (halves.length != 2) return const [];
        final stack = _rows(halves[1], n - 1, g);
        if (stack.length != n - 1) return const [];
        return [halves[0], ...stack];
      case TileLayout.grid2x2:
        final halves = _columns(area, const [1, 1], g);
        if (halves.length != 2) return const [];
        if (n == 2) return halves;
        final right = _rows(halves[1], 2, g);
        if (right.length != 2) return const [];
        if (n == 3) return [halves[0], ...right];
        final left = _rows(halves[0], 2, g);
        if (left.length != 2) return const [];
        return [left[0], right[0], left[1], right[1]];
      case TileLayout.monocle:
        return List.filled(n, area);
    }
  }

  /// Left or right half of `area`, the same frames as 50/50.
  static PixelRect? snap(TileSnap side, PixelRect area, int gap) {
    final halves = _columns(area, const [1, 1], math.max(gap, 0));
    if (halves.length != 2) return null;
    return side == TileSnap.left ? halves[0] : halves[1];
  }

  /// A window filling `area` (every edge within `TileTracker.dragThreshold`) counts as maximized.
  static bool isMaximized(PixelRect bounds, PixelRect area) => TileTracker.isWithin(bounds, area);

  /// Where Restore Size puts a maximized window with no earlier frame: half the area's width and
  /// 72% of its height, centred (the phone's own default window size).
  static PixelRect? restoredFrame(PixelRect area) {
    final w = math.max(area.width ~/ 2, math.min(area.width, 480));
    final h = math.max(area.height * 72 ~/ 100, math.min(area.height, 480));
    final left = area.left + (area.width - w) ~/ 2;
    final top = area.top + (area.height - h) ~/ 2;
    return PixelRect.of(left, top, left + w, top + h);
  }

  static List<PixelRect> _columns(PixelRect area, List<int> weights, int gap) => [
        for (final s in _segments(area.left, area.right, weights, gap)) PixelRect.of(s.lo, area.top, s.hi, area.bottom),
      ].whereType<PixelRect>().toList();

  static List<PixelRect> _rows(PixelRect area, int count, int gap) => [
        for (final s in _segments(area.top, area.bottom, List.filled(count, 1), gap)) PixelRect.of(area.left, s.lo, area.right, s.hi),
      ].whereType<PixelRect>().toList();

  /// Splits `[lo, hi)` into `weights.length` non-empty parts `gap` apart. The last part ends at
  /// `hi`. The gap is dropped when the span is too short to keep every part at least 1 px.
  static List<({int lo, int hi})> _segments(int lo, int hi, List<int> weights, int gap) {
    final k = weights.length;
    final total = weights.fold(0, (a, b) => a + b);
    if (k == 0 || total <= 0 || weights.any((w) => w <= 0)) return const [];
    final span = hi - lo;
    var g = gap;
    if (span - g * (k - 1) < total) g = 0;
    final avail = span - g * (k - 1);
    if (avail < total) return const [];
    final out = <({int lo, int hi})>[];
    var cumulative = 0;
    for (var i = 0; i < k; i++) {
      final start = lo + avail * cumulative ~/ total + g * i;
      cumulative += weights[i];
      final end = lo + avail * cumulative ~/ total + g * i;
      out.add((lo: start, hi: end));
    }
    return out;
  }
}

/// What `TileTracker.evaluate` found in a poll.
class TileTrackerAction {
  const TileTrackerAction._(this.kind, this.taskId);

  /// The task kept its old bounds: mark it resizeable (`task resizeable <id> 2`) and resend once.
  const TileTrackerAction.makeResizeableAndRetry(int id) : this._('retry', id);

  /// The retry was ignored too: leave the window floating.
  const TileTrackerAction.giveUp(int id) : this._('giveUp', id);

  /// The window took the target's size but not its position: send the same frame once more.
  const TileTrackerAction.resend(int id) : this._('resend', id);

  /// A settled window moved or resized by more than the threshold: the user dragged it.
  const TileTrackerAction.userMovedWindow(int id) : this._('moved', id);

  final String kind;
  final int taskId;

  @override
  bool operator ==(Object other) => other is TileTrackerAction && other.kind == kind && other.taskId == taskId;
  @override
  int get hashCode => Object.hash(kind, taskId);
  @override
  String toString() => '$kind($taskId)';
}

sealed class TileState {
  const TileState();
}

/// Sent; waiting for a poll that started after `sentAt`.
final class TileAwaiting extends TileState {
  const TileAwaiting(this.target, this.before, this.sentAt);
  final PixelRect target;
  final PixelRect before;
  final DateTime sentAt;
  @override
  bool operator ==(Object other) => other is TileAwaiting && other.target == target && other.before == before && other.sentAt == sentAt;
  @override
  int get hashCode => Object.hash(target, before, sentAt);
}

/// A retry was requested; waits for the resend to be recorded.
final class TileRetryPending extends TileState {
  const TileRetryPending(this.target);
  final PixelRect target;
  @override
  bool operator ==(Object other) => other is TileRetryPending && other.target == target;
  @override
  int get hashCode => target.hashCode;
}

/// In place (or app-adjusted). Moving it more than the threshold from `baseline` is a drag.
final class TileSettled extends TileState {
  const TileSettled(this.baseline);
  final PixelRect baseline;
  @override
  bool operator ==(Object other) => other is TileSettled && other.baseline == baseline;
  @override
  int get hashCode => baseline.hashCode;
}

/// Resize bookkeeping per task. A batch is recorded once its shell call has completed; only polls
/// that started after that are evaluated, so a poll already in flight never reads as "ignored".
class TileTracker {
  /// px per edge.
  static const dragThreshold = 8;

  final Map<int, TileState> _entries = {};
  final Set<int> _retried = {};

  /// Tasks whose current batch was already resent for landing at the wrong position.
  final Set<int> _repositioned = {};

  /// Tasks whose resize was ignored twice; tiling leaves them floating.
  final Set<int> givenUp = {};

  TileState? stateOf(int taskId) => _entries[taskId];

  /// Where the last batch put `taskId`, while it is tracked.
  PixelRect? targetOf(int taskId) => switch (_entries[taskId]) {
        TileAwaiting(:final target) => target,
        TileRetryPending(:final target) => target,
        TileSettled(:final baseline) => baseline,
        null => null,
      };

  void recordSent(int taskId, {required PixelRect target, required PixelRect before, required DateTime sentAt, bool isResend = false}) {
    _entries[taskId] = TileAwaiting(target, before, sentAt);
    if (!isResend) _repositioned.remove(taskId);
  }

  /// Stops tracking `taskId` (a new batch for it is about to be sent). Retry history is kept.
  void forget(int taskId) => _entries.remove(taskId);

  /// Stops tracking every task (Floating). Retry history is kept for the session.
  void forgetAll() => _entries.clear();

  /// The `task resizeable` retry could not be sent (or never completed): leave the window floating.
  void giveUp(int taskId) {
    _entries.remove(taskId);
    _retried.add(taskId);
    givenUp.add(taskId);
  }

  List<TileTrackerAction> evaluate(List<PhoneTask> polled, DateTime pollStartedAt) {
    final byId = <int, PhoneTask>{};
    for (final t in polled) {
      byId.putIfAbsent(t.taskId, () => t);
    }
    final actions = <TileTrackerAction>[];
    for (final id in _entries.keys.toList()..sort()) {
      final state = _entries[id];
      if (state == null) continue;
      final task = byId[id];
      if (task == null) {
        // The window closed.
        _entries.remove(id);
        continue;
      }
      switch (state) {
        case TileAwaiting(:final target, :final before, :final sentAt):
          if (pollStartedAt.isBefore(sentAt)) continue;
          if (isWithin(task.bounds, target)) {
            _entries[id] = TileSettled(task.bounds);
          } else if (isWithin(task.bounds, before)) {
            if (_retried.contains(id)) {
              _entries.remove(id);
              givenUp.add(id);
              actions.add(TileTrackerAction.giveUp(id));
            } else {
              _retried.add(id);
              _entries[id] = TileRetryPending(target);
              actions.add(TileTrackerAction.makeResizeableAndRetry(id));
            }
          } else if (hasSameSize(task.bounds, target) && !_repositioned.contains(id)) {
            _repositioned.add(id);
            _entries[id] = TileRetryPending(target);
            actions.add(TileTrackerAction.resend(id));
          } else {
            // The app enforced its own size (for example a minimum width): not a drag.
            _entries[id] = TileSettled(task.bounds);
          }
        case TileRetryPending():
          continue;
        case TileSettled(:final baseline):
          if (!isWithin(task.bounds, baseline)) {
            _entries.remove(id);
            actions.add(TileTrackerAction.userMovedWindow(id));
          }
      }
    }
    return actions;
  }

  /// Every edge within `threshold` px.
  static bool isWithin(PixelRect a, PixelRect b, {int threshold = dragThreshold}) =>
      (a.left - b.left).abs() <= threshold &&
      (a.top - b.top).abs() <= threshold &&
      (a.right - b.right).abs() <= threshold &&
      (a.bottom - b.bottom).abs() <= threshold;

  /// Width and height each within `threshold` px.
  static bool hasSameSize(PixelRect a, PixelRect b, {int threshold = dragThreshold}) =>
      (a.width - b.width).abs() <= threshold && (a.height - b.height).abs() <= threshold;
}
