// Ports PcModeTaskbarCoreTests, PcModeTrayCoreTests, AppDrawerCoreTests and WindowCycleTests.

import 'package:conduit_windows/pcmode/pc_mode_core.dart';
import 'package:conduit_windows/pcmode/pc_mode_taskbar_core.dart';
import 'package:conduit_windows/pcmode/pc_mode_tray_core.dart';
import 'package:conduit_windows/pcmode/phone_tasks.dart';
import 'package:flutter_test/flutter_test.dart';

PhoneTask window(int id, String component, {int zOrder = 0, bool visible = true}) => PhoneTask(
      taskId: id,
      rootTaskId: id,
      displayId: 91,
      component: component,
      bounds: PixelRect.of(0, 0, 800, 600)!,
      isVisible: visible,
      zOrder: zOrder,
    );

void main() {
  group('PinnedApps', () {
    test('dedupes, caps and drops invalid names', () {
      final names = ['com.android.settings', 'com.android.settings', 'com.a;b', 'com', 'org.mozilla.firefox', for (var i = 1; i <= 20; i++) 'com.example.app$i'];
      final pinned = PinnedApps(names);
      expect(pinned.packages.length, PinnedApps.maxCount);
      expect(pinned.packages.take(2), ['com.android.settings', 'org.mozilla.firefox']);
      expect(pinned.isFull, isTrue);
      expect(pinned.contains('com.a;b'), isFalse);
    });

    test('pin, unpin and toggle', () {
      final pinned = PinnedApps();
      expect(pinned.pin('com.android.settings'), isTrue);
      expect(pinned.pin('com.android.settings'), isTrue);
      expect(pinned.packages, ['com.android.settings']);
      expect(pinned.pin('com.a b'), isFalse);
      expect(pinned.toggle('org.mozilla.firefox'), isTrue);
      expect(pinned.packages, ['com.android.settings', 'org.mozilla.firefox']);
      expect(pinned.toggle('com.android.settings'), isFalse);
      expect(pinned.packages, ['org.mozilla.firefox']);
      pinned.unpin('org.mozilla.firefox');
      expect(pinned.packages, isEmpty);
    });

    test('pin returns false when full', () {
      final pinned = PinnedApps([for (var i = 1; i <= 12; i++) 'com.example.app$i']);
      expect(pinned.isFull, isTrue);
      expect(pinned.pin('com.example.extra'), isFalse);
      expect(pinned.toggle('com.example.extra'), isFalse);
      expect(pinned.packages.length == 12 && !pinned.contains('com.example.extra'), isTrue);
      expect(pinned.pin('com.example.app3'), isTrue);
    });

    test('round trips and drops tampered entries', () {
      final pinned = PinnedApps(['com.android.settings', 'org.mozilla.firefox']);
      expect(PinnedApps.decode(pinned.encoded()), pinned);
      expect(PinnedApps.defaultsKey, 'conduit.pcMode.pinnedPackages');
      const json = r'["com.android.settings", 42, "com.a/.B", "$(reboot)", "com.android.settings", null, "org.mozilla.firefox"]';
      expect(PinnedApps.decode(json).packages, ['com.android.settings', 'org.mozilla.firefox']);
      expect(PinnedApps.decode('{"a": "com.android.settings"}').packages, isEmpty);
      expect(PinnedApps.decode('not json').packages, isEmpty);
      expect(PinnedApps.decode(null).packages, isEmpty);
    });
  });

  group('TaskbarItems', () {
    test('pinned first, then running in z-order', () {
      final pinned = PinnedApps(['com.android.settings', 'org.mozilla.firefox', 'com.example.notes']);
      final windows = [
        window(12, 'com.example.chat/.Main', zOrder: 0),
        window(11, 'org.mozilla.firefox/org.mozilla.fenix.HomeActivity', zOrder: 1),
        window(14, 'com.android.filemanager/.FileManagerActivity', zOrder: 2),
        window(13, 'org.mozilla.firefox/org.mozilla.fenix.HomeActivity', zOrder: 3),
      ];
      final items = TaskbarItems.make(pinned, windows);
      expect(items.map((i) => i.package), ['com.android.settings', 'org.mozilla.firefox', 'com.example.notes', 'com.example.chat', 'com.android.filemanager']);
      expect(items.map((i) => i.isPinned), [true, true, true, false, false]);
      expect(items[0].taskIds.isEmpty && !items[0].isRunning, isTrue);
      expect(items[1].taskIds, [11, 13]);
      expect(items.map((i) => i.isFocused), [false, false, false, true, false]);
    });

    test('focus needs a visible top window; hidden apps are minimized', () {
      final hidden = [window(5, 'com.example.chat/.Main', zOrder: 1, visible: false), window(6, 'com.android.settings/.Settings', zOrder: 2, visible: false)];
      expect(TaskbarItems.focusedWindow(hidden), isNull);
      final items = TaskbarItems.make(PinnedApps(), hidden);
      expect(items.every((i) => !i.isFocused && i.isMinimized), isTrue);
      expect(TaskbarItems.focusedWindow([window(6, 'com.android.settings/.Settings'), ...hidden])?.taskId, 6);
    });

    test('explicit focus overrides the poll', () {
      final windows = [window(5, 'com.example.chat/.Main', zOrder: 0), window(6, 'com.android.settings/.Settings', zOrder: 1)];
      expect(TaskbarItems.make(PinnedApps(), windows, focusedTaskId: 6, useFocusOverride: true).map((i) => i.isFocused), [false, true]);
      expect(TaskbarItems.make(PinnedApps(), windows, focusedTaskId: null, useFocusOverride: true).every((i) => !i.isFocused), isTrue);
    });
  });

  group('TaskbarFit', () {
    test('shows everything that fits, else keeps room for the overflow button', () {
      expect(TaskbarFit.visibleCount(count: 5, available: 196, itemWidth: 36, spacing: 4, overflowWidth: 40), 5);
      expect(TaskbarFit.visibleCount(count: 0, available: 500, itemWidth: 36, spacing: 4, overflowWidth: 40), 0);
      expect(TaskbarFit.visibleCount(count: 5, available: 195, itemWidth: 36, spacing: 4, overflowWidth: 40), 3);
      expect(TaskbarFit.visibleCount(count: 5, available: 60, itemWidth: 36, spacing: 4, overflowWidth: 40), 0);
      expect(TaskbarFit.visibleCount(count: 12, available: 1000, itemWidth: 36, spacing: 4, overflowWidth: 40), 12);
      expect(TaskbarFit.visibleCount(count: 3, available: -20, itemWidth: 36, spacing: 4, overflowWidth: 40), 0);
    });
  });

  group('ScrcpyWindowPick and placement', () {
    ScrcpyWindowCandidate c(int hwnd, int pid, int w, int h, {bool visible = true, bool minimized = false}) =>
        ScrcpyWindowCandidate(hwnd: hwnd, pid: pid, bounds: ScreenRect(10, 40, w, h), isVisible: visible, isMinimized: minimized);

    test('picks the largest visible window of the pid', () {
      final list = [c(1, 300, 2000, 1200), c(2, 400, 1280, 800), c(3, 400, 1600, 1000), c(4, 400, 3000, 2000, minimized: true), c(5, 400, 2400, 1400, visible: false)];
      expect(ScrcpyWindowPick.pick(list, 400)?.hwnd, 3);
      expect(ScrcpyWindowPick.pick([c(1, 300, 2000, 1200), c(6, 400, 0, 900)], 400), isNull);
      expect(ScrcpyWindowPick.pick([], 300), isNull);
    });

    test('strip sits under the window inside the work area', () {
      const work = ScreenRect(0, 0, 1512, 944);
      expect(TaskbarPlacement.strip(const ScreenRect(156, 28, 1200, 868), 48, work), const ScreenRect(156, 896, 1200, 48));
      expect(TaskbarPlacement.strip(const ScreenRect(156, 60, 1200, 868), 48, work).y, 896);
      expect(TaskbarPlacement.strip(const ScreenRect(156, 60, 1200, 868), 48, null).y, 928);
    });
  });

  group('NotificationUnread', () {
    test('counts notifications not seen while the popover was open', () {
      final u = NotificationUnread();
      expect(u.update({}, viewing: false), 0);
      expect(u.update({'a': 100, 'b': 200}, viewing: false), 2);
      expect(u.update({'a': 100, 'b': 200}, viewing: true), 0);
      expect(u.update({'a': 100, 'b': 200}, viewing: false), 0);
      expect(u.update({'a': 100, 'b': 200, 'c': 300}, viewing: false), 1);
    });

    test('a newer post under the same key is unread again; gone keys are forgotten', () {
      final u = NotificationUnread();
      u.update({'chat': 100}, viewing: true);
      expect(u.update({'chat': 100}, viewing: false), 0);
      expect(u.update({'chat': 250}, viewing: false), 1);
      final v = NotificationUnread();
      v.update({'a': 1, 'b': 2}, viewing: true);
      expect(v.update({'b': 2}, viewing: false), 0);
      expect(v.seen, {'b': 2});
      expect(v.update({'a': 1, 'b': 2}, viewing: false), 1);
      v.reset();
      expect(v.update({'a': 1, 'b': 2}, viewing: false), 2);
    });
  });

  group('PcModeTrayText', () {
    test('badge, status and display lines', () {
      expect(PcModeTrayText.badge(0), isNull);
      expect(PcModeTrayText.badge(-1), isNull);
      expect(PcModeTrayText.badge(99), '99');
      expect(PcModeTrayText.badge(100), '99+');
      expect(PcModeTrayText.statusLine(route: 'USB', refreshRate: 60, batteryPercent: 82), 'USB · 60 Hz · 82%');
      expect(PcModeTrayText.statusLine(route: 'Wi-Fi', refreshRate: 60), 'Wi-Fi · 60 Hz');
      expect(PcModeTrayText.statusLine(batteryPercent: 7), '7%');
      expect(PcModeTrayText.statusLine(route: '', refreshRate: 0, batteryPercent: 101), '');
      expect(PcModeTrayText.displayLine(id: 42, width: 2928, height: 1744), 'Display #42 · 2928 × 1744');
    });

    test('battery icons', () {
      expect(PcModeTrayText.batteryIconName(percent: 82, charging: false), 'battery_5_bar');
      expect(PcModeTrayText.batteryIconName(percent: 82, charging: true), 'battery_charging_full');
      expect(PcModeTrayText.batteryIconName(percent: 95, charging: false), 'battery_full');
      expect(PcModeTrayText.batteryIconName(percent: 94, charging: false), 'battery_6_bar');
      expect(PcModeTrayText.batteryIconName(percent: 50, charging: false), 'battery_3_bar');
      expect(PcModeTrayText.batteryIconName(percent: 6, charging: false), 'battery_0_bar');
      expect(PcModeTrayText.batteryIconName(percent: -3, charging: false), 'battery_alert');
      expect({for (var p = 0; p <= 100; p++) PcModeTrayText.batteryIconName(percent: p, charging: false)},
          {'battery_alert', 'battery_0_bar', 'battery_1_bar', 'battery_2_bar', 'battery_3_bar', 'battery_4_bar', 'battery_5_bar', 'battery_6_bar', 'battery_full'});
    });

    test('volume bar and stepping', () {
      const v = MediaVolume(level: 7, min: 0, max: 15);
      expect(PcModeTrayText.volumeFraction(v), closeTo(7 / 15, 1e-9));
      expect(PcModeTrayText.volumeLabel(v), '7/15');
      expect(PcModeTrayText.volumeFraction(const MediaVolume(level: 0, min: 0, max: 0)), 0);
      expect(PcModeTrayText.volumeFraction(const MediaVolume(level: 3, min: 1, max: 5)), 0.5);
      expect(PcModeTrayText.stepped(v, up: true), const MediaVolume(level: 8, min: 0, max: 15));
      expect(PcModeTrayText.stepped(const MediaVolume(level: 15, min: 0, max: 15), up: true).level, 15);
      expect(PcModeTrayText.stepped(const MediaVolume(level: 0, min: 0, max: 15), up: false).level, 0);
    });
  });

  group('AppDrawer', () {
    test('search ignores case and diacritics; every word must match', () {
      expect(AppDrawerSearch.matches(query: '', label: 'Settings', package: 'com.android.settings'), isTrue);
      expect(AppDrawerSearch.terms('  '), isEmpty);
      expect(AppDrawerSearch.matches(query: 'SETT', label: 'Settings', package: 'com.android.settings'), isTrue);
      expect(AppDrawerSearch.matches(query: 'cafe', label: 'Café Menu', package: 'org.example.menu'), isTrue);
      expect(AppDrawerSearch.matches(query: 'CAFÉ', label: 'Cafe Menu', package: 'org.example.menu'), isTrue);
      expect(AppDrawerSearch.matches(query: 'ｍａｐｓ', label: 'Maps', package: 'com.google.android.apps.maps'), isTrue);
      expect(AppDrawerSearch.matches(query: 'maps', label: 'Google Karten', package: 'com.google.android.apps.maps'), isTrue);
      expect(AppDrawerSearch.matches(query: 'camera', label: 'Settings', package: 'com.android.settings'), isFalse);
      expect(AppDrawerSearch.matches(query: 'goo map', label: 'Google Maps', package: 'com.google.android.apps.maps'), isTrue);
      expect(AppDrawerSearch.matches(query: 'goo mail', label: 'Google Maps', package: 'com.google.android.apps.maps'), isFalse);
      expect(AppDrawerSearch.terms(' Goo  MAP '), ['goo', 'map']);
      final key = AppDrawerSearch.key(label: 'Café', package: 'org.example.cafe');
      expect(AppDrawerSearch.matchesTerms(AppDrawerSearch.terms('CAFE'), key), isTrue);
      expect(AppDrawerSearch.matchesTerms(const [], key), isTrue);
      expect(AppDrawerSearch.matchesTerms(AppDrawerSearch.terms('tea'), key), isFalse);
    });

    test('geometry: 80 x 75 percent, capped, with a usable minimum', () {
      expect(AppDrawerGeometry.size(1200, 800), (width: 960.0, height: 600.0));
      expect(AppDrawerGeometry.size(2560, 1392), (width: 1040.0, height: 680.0));
      expect(AppDrawerGeometry.size(1440, 852), (width: 1040.0, height: 639.0));
      expect(AppDrawerGeometry.size(560, 420), (width: 480.0, height: 360.0));
      expect(AppDrawerGeometry.size(400, 300), (width: 400.0, height: 300.0));
      expect(AppDrawerGeometry.size(0, 0), (width: 0.0, height: 0.0));
      expect(AppDrawerGeometry.size(1001, 703), (width: 800.0, height: 527.0));
      expect(AppDrawerFilter.pinned.includes(isPinned: false, isSystem: true), isFalse);
      expect(AppDrawerFilter.system.includes(isPinned: false, isSystem: true), isTrue);
    });
  });

  group('WindowCycle', () {
    PhoneTask w(int id, int z) => window(id, 'com.example.app$id/.Main', zOrder: z);

    test('wraps around in task id order', () {
      expect(WindowCycle.next([], null), isNull);
      expect(WindowCycle.previous([], 7), isNull);
      expect(WindowCycle.next([w(7, 0)], 7)?.taskId, 7);
      final windows = [w(30, 0), w(10, 1), w(20, 2)];
      expect(WindowCycle.next(windows, 30)?.taskId, 10);
      expect(WindowCycle.next(windows, 10)?.taskId, 20);
      expect(WindowCycle.next(windows, 20)?.taskId, 30);
      expect(WindowCycle.previous(windows, 10)?.taskId, 30);
      expect(WindowCycle.previous(windows, 30)?.taskId, 20);
      expect(WindowCycle.next([w(20, 0), w(10, 1), w(30, 2)], null)?.taskId, 10);
      expect(WindowCycle.previous([w(20, 0), w(10, 1), w(30, 2)], null)?.taskId, 30);
      expect(WindowCycle.next([w(20, 0), w(10, 1), w(30, 2)], 99)?.taskId, 10);
    });
  });
}
