// Port of Helpers/PcModeTaskbarCore.swift: pure PC Mode taskbar state. Pinned apps, the merged
// pinned + running item list, overflow fitting, and picking / placing around the scrcpy window.
// No I/O and no Flutter. Screen geometry is in Windows physical pixels with a top-left origin.

import 'dart:convert';

import 'phone_tasks.dart';

/// A rectangle on this PC's virtual desktop: physical pixels, origin at the top-left of the primary
/// monitor, y growing down (Win32 coordinates).
class ScreenRect {
  const ScreenRect(this.x, this.y, this.width, this.height);

  final int x;
  final int y;
  final int width;
  final int height;

  int get right => x + width;
  int get bottom => y + height;
  double get centerX => x + width / 2;

  bool intersects(ScreenRect o) => x < o.right && o.x < right && y < o.bottom && o.y < bottom;
  bool contains(int px, int py) => px >= x && px < right && py >= y && py < bottom;

  Map<String, int> toJson() => {'x': x, 'y': y, 'w': width, 'h': height};
  static ScreenRect? fromJson(Object? j) {
    if (j is! Map) return null;
    final x = j['x'], y = j['y'], w = j['w'], h = j['h'];
    if (x is! int || y is! int || w is! int || h is! int) return null;
    return ScreenRect(x, y, w, h);
  }

  @override
  bool operator ==(Object other) => other is ScreenRect && other.x == x && other.y == y && other.width == width && other.height == height;
  @override
  int get hashCode => Object.hash(x, y, width, height);
  @override
  String toString() => 'ScreenRect($x, $y, ${width}x$height)';
}

/// Apps pinned to the taskbar, in pin order. Only valid Android package names are kept, each once,
/// at most `maxCount`. Saved in the prefs under `defaultsKey` as a JSON array of strings.
class PinnedApps {
  PinnedApps([List<String> packages = const []]) {
    for (final p in packages) {
      if (_packages.length < maxCount && AndroidName.isValidPackage(p) && !_packages.contains(p)) _packages.add(p);
    }
  }

  static const maxCount = 12;
  static const defaultsKey = 'conduit.pcMode.pinnedPackages';

  final List<String> _packages = [];
  List<String> get packages => List.unmodifiable(_packages);

  bool get isFull => _packages.length >= maxCount;
  bool contains(String package) => _packages.contains(package);

  /// True when `package` is pinned afterwards; false for an invalid name or a full list.
  bool pin(String package) {
    if (!AndroidName.isValidPackage(package)) return false;
    if (_packages.contains(package)) return true;
    if (isFull) return false;
    _packages.add(package);
    return true;
  }

  void unpin(String package) => _packages.remove(package);

  /// Unpins a pinned package, otherwise pins it. Returns whether it is pinned afterwards.
  bool toggle(String package) {
    if (contains(package)) {
      unpin(package);
      return false;
    }
    return pin(package);
  }

  /// The prefs value (a JSON list of strings).
  List<String> encoded() => packages;

  /// Entries that are not strings, not valid package names, duplicates, or past the cap are
  /// dropped; anything that is not a list decodes as no pins. Accepts the list itself or its JSON
  /// text.
  static PinnedApps decode(Object? data) {
    Object? list = data;
    if (data is String) {
      try {
        list = jsonDecode(data);
      } catch (_) {
        return PinnedApps();
      }
    }
    if (list is! List) return PinnedApps();
    return PinnedApps(list.whereType<String>().toList());
  }

  @override
  bool operator ==(Object other) => other is PinnedApps && _listEquals(other._packages, _packages);
  @override
  int get hashCode => Object.hashAll(_packages);
}

/// One taskbar app button.
class TaskbarItem {
  const TaskbarItem({required this.package, required this.isPinned, required this.taskIds, required this.isFocused, this.isMinimized = false});

  final String package;
  final bool isPinned;

  /// This app's windows on the PC Mode display, top first.
  final List<int> taskIds;

  /// Holds the focused window.
  final bool isFocused;

  /// Running, and none of its windows is visible: minimized or hidden behind the desktop by Home.
  final bool isMinimized;

  String get id => package;
  bool get isRunning => taskIds.isNotEmpty;

  Map<String, Object> toJson() => {'package': package, 'pinned': isPinned, 'tasks': taskIds, 'focused': isFocused, 'minimized': isMinimized};
  static TaskbarItem fromJson(Map j) => TaskbarItem(
        package: j['package'] as String,
        isPinned: j['pinned'] as bool,
        taskIds: (j['tasks'] as List).cast<int>(),
        isFocused: j['focused'] as bool,
        isMinimized: j['minimized'] as bool,
      );

  @override
  bool operator ==(Object other) =>
      other is TaskbarItem &&
      other.package == package &&
      other.isPinned == isPinned &&
      _listEquals(other.taskIds, taskIds) &&
      other.isFocused == isFocused &&
      other.isMinimized == isMinimized;
  @override
  int get hashCode => Object.hash(package, isPinned, Object.hashAll(taskIds), isFocused, isMinimized);
}

abstract final class TaskbarItems {
  /// The window with keyboard focus: the top window, if it is visible and nothing (such as the
  /// desktop after "show desktop") sits above it.
  static PhoneTask? focusedWindow(List<PhoneTask> windows) {
    for (final w in windows) {
      if (w.isVisible && w.zOrder == 0) return w;
    }
    return null;
  }

  /// Pinned apps in pin order, then running apps that are not pinned, in z-order. `focusedTaskId`
  /// overrides the poll's focus (the taskbar shows a click's focus before the phone reports it);
  /// leave it out to use the poll's.
  static List<TaskbarItem> make(PinnedApps pinned, List<PhoneTask> windows, {int? focusedTaskId, bool useFocusOverride = false}) {
    final focused = useFocusOverride ? focusedTaskId : focusedWindow(windows)?.taskId;
    final running = <String, List<int>>{};
    final anyVisible = <String>{};
    final order = <String>[];
    for (final w in windows) {
      final pkg = w.package;
      if (pkg.isEmpty) continue;
      if (!running.containsKey(pkg)) order.add(pkg);
      (running[pkg] ??= []).add(w.taskId);
      if (w.isVisible) anyVisible.add(pkg);
    }
    TaskbarItem item(String pkg, bool isPinned) {
      final ids = running[pkg] ?? const <int>[];
      return TaskbarItem(
        package: pkg,
        isPinned: isPinned,
        taskIds: ids,
        isFocused: focused != null && ids.contains(focused),
        isMinimized: ids.isNotEmpty && !anyVisible.contains(pkg),
      );
    }

    return [
      for (final p in pinned.packages) item(p, true),
      for (final p in order)
        if (!pinned.contains(p)) item(p, false),
    ];
  }
}

/// How many taskbar buttons fit in a zone without clipping.
abstract final class TaskbarFit {
  /// All `count` items when they fit in `available` px; otherwise as many as fit next to an
  /// overflow button of `overflowWidth` (which includes its own spacing).
  static int visibleCount({required int count, required double available, required double itemWidth, required double spacing, required double overflowWidth}) {
    if (count <= 0 || itemWidth <= 0) return 0;
    final s = spacing < 0 ? 0.0 : spacing;
    final all = count * itemWidth + (count - 1) * s;
    if (all <= available) return count;
    final room = available - overflowWidth;
    if (room < itemWidth) return 0;
    final fit = ((room + s) / (itemWidth + s)).floor();
    return fit.clamp(0, count - 1);
  }
}

/// A top-level window of the scrcpy process (from the Rust `windowsOfProcesses`), reduced to what
/// PC Mode needs.
class ScrcpyWindowCandidate {
  const ScrcpyWindowCandidate({required this.hwnd, required this.pid, required this.bounds, required this.isVisible, this.isMinimized = false});

  final int hwnd;
  final int pid;
  final ScreenRect bounds;
  final bool isVisible;
  final bool isMinimized;
}

abstract final class ScrcpyWindowPick {
  /// The largest visible, non-minimized window owned by `pid` (scrcpy's video window).
  static ScrcpyWindowCandidate? pick(List<ScrcpyWindowCandidate> windows, int pid) {
    ScrcpyWindowCandidate? best;
    for (final w in windows) {
      if (w.pid != pid || !w.isVisible || w.isMinimized || w.bounds.width <= 0 || w.bounds.height <= 0) continue;
      if (best == null) {
        best = w;
        continue;
      }
      final a = w.bounds.width * w.bounds.height, b = best.bounds.width * best.bounds.height;
      if (a > b || (a == b && w.hwnd < best.hwnd)) best = w;
    }
    return best;
  }
}

abstract final class TaskbarPlacement {
  /// The strip directly under `window`, as wide as the window. When that would leave the work
  /// area, the strip moves up to its bottom edge.
  static ScreenRect strip(ScreenRect window, int height, ScreenRect? workArea) {
    var y = window.bottom;
    if (workArea != null && y + height > workArea.bottom) y = workArea.bottom - height;
    return ScreenRect(window.x, y, window.width, height);
  }
}

bool _listEquals<T>(List<T> a, List<T> b) {
  if (a.length != b.length) return false;
  for (var i = 0; i < a.length; i++) {
    if (a[i] != b[i]) return false;
  }
  return true;
}
