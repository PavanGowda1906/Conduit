// Ports TileEngineTests and TileTrackerTests.

import 'package:conduit_windows/pcmode/phone_shell_command.dart';
import 'package:conduit_windows/pcmode/phone_tasks.dart';
import 'package:conduit_windows/pcmode/tile_engine.dart';
import 'package:flutter_test/flutter_test.dart';

PixelRect r(int l, int t, int rr, int b) => PixelRect.of(l, t, rr, b)!;

bool intersects(PixelRect a, PixelRect b) => a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;

void expectNoSeams(List<PixelRect> frames, PixelRect area, int gap, String label) {
  for (final f in frames) {
    if (f.right < area.right) {
      expect(frames.any((o) => o.left == f.right + gap && o.top < f.bottom && f.top < o.bottom), isTrue, reason: '$label right of $f');
    }
    if (f.left > area.left) {
      expect(frames.any((o) => o.right + gap == f.left && o.top < f.bottom && f.top < o.bottom), isTrue, reason: '$label left of $f');
    }
    if (f.bottom < area.bottom) {
      expect(frames.any((o) => o.top == f.bottom + gap && o.left < f.right && f.left < o.right), isTrue, reason: '$label below $f');
    }
    if (f.top > area.top) {
      expect(frames.any((o) => o.bottom + gap == f.top && o.left < f.right && f.left < o.right), isTrue, reason: '$label above $f');
    }
  }
}

void main() {
  const areas = [(2560, 1504), (2927, 1745)];
  int expectedCount(TileLayout l, int count) => [count, l.capacity, PhoneShellCommand.maxResizeBatch].reduce((a, b) => a < b ? a : b);

  group('TileEngine', () {
    test('every layout partitions the area without gaps', () {
      for (final (w, h) in areas) {
        final a = r(0, 0, w, h);
        for (final layout in TileLayout.values.where((l) => l != TileLayout.monocle)) {
          for (var count = 1; count <= 5; count++) {
            final frames = TileEngine.frames(layout, count, a, 0);
            final label = '$layout $count on ${w}x$h';
            expect(frames.length, expectedCount(layout, count), reason: label);
            expect(frames.map((f) => f.width * f.height).reduce((x, y) => x + y), a.width * a.height, reason: label);
            for (var i = 0; i < frames.length; i++) {
              for (final g in frames.skip(i + 1)) {
                expect(intersects(frames[i], g), isFalse, reason: label);
              }
            }
            expectNoSeams(frames, a, 0, label);
          }
        }
      }
    });

    test('gaps sit only between tiles', () {
      for (final (w, h) in areas) {
        final a = r(0, 0, w, h);
        final gap = TileEngine.gap(240);
        expect(gap, 9);
        for (final layout in TileLayout.values.where((l) => l != TileLayout.monocle)) {
          for (var count = 1; count <= 5; count++) {
            final frames = TileEngine.frames(layout, count, a, gap);
            final label = '$layout $count gap on ${w}x$h';
            expect(frames.length, expectedCount(layout, count), reason: label);
            expect(frames.map((f) => f.left).reduce((x, y) => x < y ? x : y), a.left, reason: label);
            expect(frames.map((f) => f.top).reduce((x, y) => x < y ? x : y), a.top, reason: label);
            expect(frames.map((f) => f.right).reduce((x, y) => x > y ? x : y), a.right, reason: label);
            expect(frames.map((f) => f.bottom).reduce((x, y) => x > y ? x : y), a.bottom, reason: label);
            expectNoSeams(frames, a, gap, label);
          }
        }
      }
    });

    test('layout shapes', () {
      final a = r(0, 0, 2560, 1504);
      expect(TileEngine.frames(TileLayout.split50, 1, a, 0), [a]);
      expect(TileEngine.frames(TileLayout.split50, 3, a, 0), [r(0, 0, 1280, 1504), r(1280, 0, 2560, 1504)]);
      expect(TileEngine.frames(TileLayout.split60, 2, a, 0).map((f) => f.width), [1536, 1024]);
      final master = TileEngine.frames(TileLayout.masterStack, 4, a, 0);
      expect(master[0], r(0, 0, 1280, 1504));
      expect(master.skip(1).every((f) => f.left == 1280 && f.right == 2560), isTrue);
      expect(master.skip(1).map((f) => f.height).reduce((x, y) => x + y), 1504);
      expect(TileEngine.frames(TileLayout.grid2x2, 3, a, 0), [r(0, 0, 1280, 1504), r(1280, 0, 2560, 752), r(1280, 752, 2560, 1504)]);
      expect(TileEngine.frames(TileLayout.grid2x2, 4, a, 0), [r(0, 0, 1280, 752), r(1280, 0, 2560, 752), r(0, 752, 1280, 1504), r(1280, 752, 2560, 1504)]);
      final odd = TileEngine.frames(TileLayout.split50, 2, r(0, 0, 2927, 1745), 9);
      expect(odd.map((f) => f.width), [1459, 1459]);
      expect(odd[1].left == odd[0].right + 9 && odd[1].right == 2927, isTrue);
    });

    test('capacity and batch limits', () {
      final a = r(0, 0, 2560, 1504);
      expect(TileEngine.frames(TileLayout.split50, 5, a, 9).length, 2);
      expect(TileEngine.frames(TileLayout.grid2x2, 5, a, 9).length, 4);
      expect(TileEngine.frames(TileLayout.masterStack, 5, a, 9).length, 5);
      expect(TileEngine.frames(TileLayout.monocle, 5, a, 9), List.filled(5, a));
      expect(TileEngine.frames(TileLayout.masterStack, 0, a, 9), isEmpty);
      expect(TileEngine.frames(TileLayout.monocle, -3, a, 9), isEmpty);
      final monocle = TileEngine.frames(TileLayout.monocle, 40, a, 9);
      expect(monocle.length, 16);
      final stack = TileEngine.frames(TileLayout.masterStack, 40, a, 9);
      expect(stack.length, 16);
      expect(stack.skip(1).every((f) => f.height > 0), isTrue);
      PhoneShellCommand.resize([for (var i = 0; i < stack.length; i++) (taskId: i + 1, bounds: stack[i])]);
      PhoneShellCommand.resize([for (var i = 0; i < monocle.length; i++) (taskId: i + 1, bounds: monocle[i])]);
    });

    test('snaps, tiny areas, gap and labels', () {
      final a = r(0, 0, 2927, 1745);
      final left = TileEngine.snap(TileSnap.left, a, 9)!;
      final right = TileEngine.snap(TileSnap.right, a, 9)!;
      expect(left.left == 0 && left.top == 0 && left.bottom == 1745, isTrue);
      expect(right.right == 2927 && right.left == left.right + 9, isTrue);
      expect(left, TileEngine.frames(TileLayout.split50, 2, a, 9)[0]);
      final small = r(0, 0, 20, 18);
      final stack = TileEngine.frames(TileLayout.masterStack, 16, small, 9);
      expect(stack.length, 16);
      expect(stack.every((f) => f.width > 0 && f.height > 0), isTrue);
      expect(TileEngine.frames(TileLayout.split50, 2, r(0, 0, 1, 10), 9), isEmpty);
      expect(TileEngine.snap(TileSnap.left, r(0, 0, 1, 10), 0), isNull);
      expect([TileEngine.gap(160), TileEngine.gap(240), TileEngine.gap(120), TileEngine.gap(0)], [6, 9, 5, 0]);
      expect(TileLayout.values.map((l) => l.shortLabel), ['50/50', '60/40', 'Master+Stack', '2×2', 'Monocle']);
      expect(TileEngine.restoredFrame(r(0, 0, 2000, 1000)), r(500, 140, 1500, 860));
    });
  });

  group('TileTracker', () {
    final t0 = DateTime.fromMillisecondsSinceEpoch(1000000);
    DateTime at(double s) => t0.add(Duration(milliseconds: (s * 1000).round()));
    PhoneTask task(int id, PixelRect b) => PhoneTask(taskId: id, rootTaskId: id, displayId: 91, component: 'com.example.app$id/.Main', bounds: b, isVisible: true, zOrder: 0);
    final before = r(307, 90, 1587, 1173);
    final target = r(0, 0, 1276, 1504);

    test('applied resize settles without actions', () {
      final t = TileTracker()..recordSent(7, target: target, before: before, sentAt: t0);
      expect(t.evaluate([task(7, target)], at(0.2)), isEmpty);
      expect(t.stateOf(7), TileSettled(target));
      final off = TileTracker()..recordSent(7, target: target, before: before, sentAt: t0);
      final nudged = r(0, 0, 1280, 1500);
      expect(off.evaluate([task(7, nudged)], at(0.2)), isEmpty);
      expect(off.stateOf(7), TileSettled(nudged));
    });

    test('polls started before the batch completed are ignored', () {
      final t = TileTracker()..recordSent(7, target: target, before: before, sentAt: t0);
      expect(t.evaluate([task(7, before)], at(-0.1)), isEmpty);
      expect(t.stateOf(7), TileAwaiting(target, before, t0));
      expect(t.evaluate([task(7, target)], at(0.3)), isEmpty);
      expect(t.stateOf(7), TileSettled(target));
    });

    test('ignored resize retries once, then gives up', () {
      final t = TileTracker()..recordSent(7, target: target, before: before, sentAt: t0);
      expect(t.evaluate([task(7, before)], at(0.2)), [const TileTrackerAction.makeResizeableAndRetry(7)]);
      expect(t.evaluate([task(7, before)], at(1.2)), isEmpty);
      expect(t.stateOf(7), TileRetryPending(target));
      t.recordSent(7, target: target, before: before, sentAt: at(1.5));
      expect(t.evaluate([task(7, before)], at(1.7)), [const TileTrackerAction.giveUp(7)]);
      expect(t.givenUp, {7});
      expect(t.stateOf(7), isNull);
      t.forgetAll();
      t.recordSent(7, target: target, before: before, sentAt: at(6.5));
      expect(t.evaluate([task(7, before)], at(6.7)), [const TileTrackerAction.giveUp(7)]);
    });

    test('retry succeeding settles; app-enforced size is not a drag', () {
      final t = TileTracker()..recordSent(7, target: target, before: before, sentAt: t0);
      t.evaluate([task(7, before)], at(0.2));
      t.recordSent(7, target: target, before: before, sentAt: at(1));
      expect(t.evaluate([task(7, target)], at(1.2)), isEmpty);
      expect(t.givenUp, isEmpty);
      final u = TileTracker()..recordSent(7, target: target, before: before, sentAt: t0);
      final adjusted = r(0, 0, 1600, 1504);
      expect(u.evaluate([task(7, adjusted)], at(0.2)), isEmpty);
      expect(u.stateOf(7), TileSettled(adjusted));
    });

    test('same size at another position is resent once', () {
      final t = TileTracker()..recordSent(7, target: target, before: before, sentAt: t0);
      final shifted = r(120, 0, 1396, 1504);
      expect(t.evaluate([task(7, shifted)], at(0.2)), [const TileTrackerAction.resend(7)]);
      t.recordSent(7, target: target, before: before, sentAt: at(0.5), isResend: true);
      expect(t.evaluate([task(7, shifted)], at(0.7)), isEmpty);
      expect(t.stateOf(7), TileSettled(shifted));
    });

    test('drag after settling switches to floating; closed windows are dropped', () {
      final t = TileTracker()
        ..recordSent(7, target: target, before: before, sentAt: t0)
        ..recordSent(8, target: r(1285, 0, 2560, 1504), before: before, sentAt: t0);
      t.evaluate([task(7, target), task(8, r(1285, 0, 2560, 1504))], at(0.2));
      expect(t.evaluate([task(7, r(8, 8, 1284, 1512)), task(8, r(1285, 0, 2560, 1504))], at(1.2)), isEmpty);
      expect(t.evaluate([task(7, r(9, 0, 1285, 1504)), task(8, r(1285, 0, 2560, 1504))], at(2.2)), [const TileTrackerAction.userMovedWindow(7)]);
      expect(t.stateOf(7), isNull);
      expect(t.evaluate([], at(3)), isEmpty);
      expect(t.stateOf(8), isNull);
      expect(TileTracker.isWithin(r(0, 0, 100, 100), r(8, 8, 108, 108)), isTrue);
      expect(TileTracker.isWithin(r(0, 0, 100, 100), r(0, 0, 100, 109)), isFalse);
    });
  });
}
