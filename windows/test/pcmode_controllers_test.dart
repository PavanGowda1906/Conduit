// Tiling controller and App Window fullscreen step against fakes (no adb, no scrcpy).

import 'dart:convert';
import 'dart:typed_data';

import 'package:conduit_windows/app/settings_store.dart';
import 'package:conduit_windows/app_windows/app_window_controller.dart';
import 'package:conduit_windows/pcmode/pc_mode_tiling_controller.dart';
import 'package:conduit_windows/pcmode/phone_shell.dart';
import 'package:conduit_windows/pcmode/phone_tasks.dart';
import 'package:conduit_windows/pcmode/tile_engine.dart';
import 'package:flutter_test/flutter_test.dart';

class FakeSession implements TilingSession {
  @override
  ({int width, int height, int dpi})? displayGeometry = (width: 2560, height: 1504, dpi: 240);
  final List<List<({int taskId, PixelRect bounds})>> resizes = [];
  final List<void Function(bool)> pending = [];
  final List<int> focused = [];
  final List<int> resizeable = [];

  @override
  void focus(PhoneTask window) => focused.add(window.taskId);

  @override
  void resize(List<({int taskId, PixelRect bounds})> entries, {void Function(bool ok)? completion}) {
    resizes.add(entries);
    if (completion != null) pending.add(completion);
  }

  @override
  void makeResizeable(int taskId, {void Function(bool ok)? completion}) {
    resizeable.add(taskId);
    completion?.call(true);
  }

  void completeAll([bool ok = true]) {
    while (pending.isNotEmpty) {
      pending.removeAt(0)(ok);
    }
  }
}

PhoneTask w(int id, PixelRect b, {int z = 0, bool visible = true}) =>
    PhoneTask(taskId: id, rootTaskId: id, displayId: 91, component: 'com.example.app$id/.Main', bounds: b, isVisible: visible, zOrder: z);

void main() {
  final small = PixelRect.of(100, 100, 900, 700)!;

  test('a layout tiles visible windows master first in one batch', () {
    final s = FakeSession();
    final t = PcModeTilingController(s, SettingsStore());
    final t0 = DateTime.now();
    t.windowsChanged([w(1, small), w(2, small, z: 1), w(3, small, z: 2, visible: false)], t0);
    t.apply(TileLayout.split50);
    expect(s.resizes.single.map((e) => e.taskId), [1, 2]);
    expect(s.resizes.single.first.bounds, PixelRect.of(0, 0, 1275, 1504));
    expect(t.layout, TileLayout.split50);
    // Clicking the active layout again is Floating.
    t.toggle(TileLayout.split50);
    expect(t.layout, isNull);
  });

  test('batches go one at a time; a newer layout replaces the queued one', () {
    final s = FakeSession();
    final t = PcModeTilingController(s, SettingsStore());
    t.windowsChanged([w(1, small), w(2, small, z: 1)], DateTime.now());
    t.apply(TileLayout.split50);
    t.apply(TileLayout.split60);
    t.apply(TileLayout.grid2x2);
    expect(s.resizes.length, 1);
    s.completeAll();
    expect(s.resizes.length, 2);
    expect(s.resizes.last.first.bounds, TileEngine.frames(TileLayout.grid2x2, 2, PixelRect.of(0, 0, 2560, 1504)!, 9).first);
  });

  test('a new window takes the master slot under Auto-Tile; a drag turns tiling off', () {
    final s = FakeSession();
    final t = PcModeTilingController(s, SettingsStore());
    t.windowsChanged([w(1, small)], DateTime.now());
    t.apply(TileLayout.split50);
    s.completeAll();
    final left = TileEngine.frames(TileLayout.split50, 1, PixelRect.of(0, 0, 2560, 1504)!, 9).first;
    t.windowsChanged([w(1, left)], DateTime.now().add(const Duration(seconds: 1)));
    expect(t.slotForNewWindow(), TileEngine.frames(TileLayout.split50, 2, PixelRect.of(0, 0, 2560, 1504)!, 9).first);
    t.windowsChanged([w(2, small), w(1, left, z: 1)], DateTime.now().add(const Duration(seconds: 2)));
    expect(s.resizes.last.first.taskId, 2);
    s.completeAll();
    // Window 1 settled at its slot, then the user moved it.
    final halves = TileEngine.frames(TileLayout.split50, 2, PixelRect.of(0, 0, 2560, 1504)!, 9);
    t.windowsChanged([w(2, halves[0]), w(1, halves[1], z: 1)], DateTime.now().add(const Duration(seconds: 3)));
    t.windowsChanged([w(2, halves[0]), w(1, PixelRect.of(1500, 40, 2400, 900)!, z: 1)], DateTime.now().add(const Duration(seconds: 4)));
    expect(t.layout, isNull);
  });

  test('maximize and restore size', () {
    final s = FakeSession();
    final t = PcModeTilingController(s, SettingsStore());
    t.windowsChanged([w(1, small)], DateTime.now());
    t.maximize(w(1, small));
    expect(s.resizes.last.single.bounds, PixelRect.of(0, 0, 2560, 1504));
    s.completeAll();
    final full = w(1, PixelRect.of(0, 0, 2560, 1504)!);
    expect(t.isMaximized(full), isTrue);
    t.toggleMaximize(full);
    expect(s.resizes.last.single.bounds, small);
  });

  test('App Window fullscreen: applied, kept freeform, or not reported', () async {
    PhoneShell shellReplying(String reply) => PhoneShell((args, {required timeout, required outputLimit}) async {
          final cmd = args.skip(3).join(' ');
          final out = cmd.startsWith('cmd window get-display-windowing-mode') ? reply : '';
          return AdbExecResult(status: 0, stdout: Uint8List.fromList(utf8.encode(out)), stderr: Uint8List(0));
        });
    expect(await AppWindowController.makeFullscreen(shellReplying('display windowing mode=fullscreen for displayId=202'), 'TESTSERIAL00001', 202), isNull);
    expect(await AppWindowController.makeFullscreen(shellReplying('display windowing mode=freeform for displayId=202'), 'TESTSERIAL00001', 202),
        'the phone kept the display freeform');
    expect(await AppWindowController.makeFullscreen(shellReplying('display windowing mode=fullscreen for displayId=7'), 'TESTSERIAL00001', 202),
        "the phone did not report the display's window mode");
    expect(AppWindowController.withoutLogLevel('WARN: Device disconnected'), 'Device disconnected');
    expect(AppWindowController.withoutLogLevel('[server] ERROR: x'), 'x');
  });
}
