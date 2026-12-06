// Port of Helpers/PhoneTasks.swift: pure parsers for the phone's window-manager shell output
// (PC Mode / App Windows). No I/O. Formats are the ones verified on Android 16 / OriginOS 6
// (scripts/probes/results/V2437-OriginOS6.md, kept local).

import 'dart:convert';

/// Swift `Int(String)`: an optional sign and ASCII digits only (no whitespace, no `0x`), within
/// the 64-bit range. Dart's `int.tryParse` is more lenient, so every parser here uses this.
int? strictInt(String s) {
  if (!_strictIntRe.hasMatch(s)) return null;
  return int.tryParse(s);
}

final _strictIntRe = RegExp(r'^[+-]?[0-9]+$');

bool _isAsciiDigit(int c) => c >= 0x30 && c <= 0x39;
bool _isAsciiLetter(int c) => (c >= 0x61 && c <= 0x7A) || (c >= 0x41 && c <= 0x5A);

/// The leading ASCII digits of `s`.
String leadingDigits(String s) {
  var i = 0;
  while (i < s.length && _isAsciiDigit(s.codeUnitAt(i))) {
    i++;
  }
  return s.substring(0, i);
}

/// Non-empty lines, split on `\n`, `\r\n` and `\r` (Swift's `isNewline`).
List<String> splitLines(String text) => text.split(RegExp(r'\r\n|\r|\n')).where((l) => l.isNotEmpty).toList();

/// Android package and component name grammar. Anything that reaches `adb shell` (which the phone's
/// `sh` parses) must pass these checks, so only `[A-Za-z0-9_.]` and one `/` get through.
abstract final class AndroidName {
  /// >= 2 dot-separated segments of `[A-Za-z][A-Za-z0-9_]*`, at most 255 bytes.
  static bool isValidPackage(String name) {
    if (name.isEmpty || utf8.encode(name).length > 255) return false;
    final segments = name.split('.');
    if (segments.length < 2) return false;
    return segments.every(_isIdentifier);
  }

  /// `pkg/fully.qualified.Class` or the short form `pkg/.Class`. No `$`: the device shell would
  /// expand it, so inner-class activities are rejected.
  static bool isValidComponent(String component) {
    if (utf8.encode(component).length > 511) return false;
    final parts = component.split('/');
    if (parts.length != 2 || !isValidPackage(parts[0])) return false;
    var cls = parts[1];
    if (cls.startsWith('.')) cls = cls.substring(1);
    if (cls.isEmpty) return false;
    return cls.split('.').every(_isIdentifier);
  }

  static String? packageOfComponent(String component) {
    if (!isValidComponent(component)) return null;
    return component.substring(0, component.indexOf('/'));
  }

  static bool _isIdentifier(String seg) {
    if (seg.isEmpty || !_isAsciiLetter(seg.codeUnitAt(0))) return false;
    return seg.codeUnits.every((c) => _isAsciiLetter(c) || _isAsciiDigit(c) || c == 0x5F);
  }
}

/// A rectangle in Android display pixels, `[left,top][right,bottom]` with right and bottom exclusive.
class PixelRect {
  const PixelRect._(this.left, this.top, this.right, this.bottom);

  static const coordinateLimit = 16384;

  /// Null unless every edge is within +-16384 and the rectangle is not empty.
  static PixelRect? of(int left, int top, int right, int bottom) {
    bool ok(int v) => v >= -coordinateLimit && v <= coordinateLimit;
    if (!ok(left) || !ok(top) || !ok(right) || !ok(bottom) || right <= left || bottom <= top) return null;
    return PixelRect._(left, top, right, bottom);
  }

  final int left;
  final int top;
  final int right;
  final int bottom;

  int get width => right - left;
  int get height => bottom - top;

  /// `[754,174][1166,906]` as printed by `cmd activity stack list`.
  static PixelRect? parseBracketed(String s) {
    final numbers = s.split(RegExp(r'[\[\],]')).where((p) => p.isNotEmpty).toList();
    if (numbers.length != 4) return null;
    final v = numbers.map(strictInt).toList();
    if (v.any((n) => n == null)) return null;
    return of(v[0]!, v[1]!, v[2]!, v[3]!);
  }

  Map<String, int> toJson() => {'l': left, 't': top, 'r': right, 'b': bottom};
  static PixelRect? fromJson(Object? j) {
    if (j is! Map) return null;
    final l = j['l'], t = j['t'], r = j['r'], b = j['b'];
    if (l is! int || t is! int || r is! int || b is! int) return null;
    return of(l, t, r, b);
  }

  @override
  bool operator ==(Object other) =>
      other is PixelRect && other.left == left && other.top == top && other.right == right && other.bottom == bottom;
  @override
  int get hashCode => Object.hash(left, top, right, bottom);
  @override
  String toString() => '[$left,$top][$right,$bottom]';
}

enum TaskWindowingMode {
  undefined('undefined'),
  fullscreen('fullscreen'),
  pinned('pinned'),
  freeform('freeform'),
  multiWindow('multi-window');

  const TaskWindowingMode(this.raw);
  final String raw;

  static TaskWindowingMode? fromRaw(String? raw) {
    for (final m in values) {
      if (m.raw == raw) return m;
    }
    return null;
  }
}

enum TaskActivityType {
  undefined,
  standard,
  home,
  recents,
  assistant,
  dream;

  static TaskActivityType? fromRaw(String? raw) {
    for (final t in values) {
      if (t.name == raw) return t;
    }
    return null;
  }
}

/// One task from `cmd activity stack list`, optionally enriched with `dumpsys` details.
class PhoneTask {
  const PhoneTask({
    required this.taskId,
    required this.rootTaskId,
    required this.displayId,
    required this.component,
    required this.bounds,
    required this.isVisible,
    required this.zOrder,
    this.windowingMode,
    this.rootActivityType,
  });

  final int taskId;
  final int rootTaskId;
  final int displayId;

  /// Base activity, `pkg/fully.qualified.Class`.
  final String component;
  final PixelRect bounds;
  final bool isVisible;

  /// Position of the task's root on its display: 0 is the top of the z-order.
  final int zOrder;

  /// From `dumpsys activity activities`; null when that part of the snapshot was missing.
  final TaskWindowingMode? windowingMode;

  /// Activity type of the task's root (`home` for launcher tasks).
  final TaskActivityType? rootActivityType;

  String get package => AndroidName.packageOfComponent(component) ?? '';

  PhoneTask copyWith({TaskWindowingMode? windowingMode, TaskActivityType? rootActivityType, bool clearDetails = false}) => PhoneTask(
        taskId: taskId,
        rootTaskId: rootTaskId,
        displayId: displayId,
        component: component,
        bounds: bounds,
        isVisible: isVisible,
        zOrder: zOrder,
        windowingMode: clearDetails ? null : (windowingMode ?? this.windowingMode),
        rootActivityType: clearDetails ? null : (rootActivityType ?? this.rootActivityType),
      );

  @override
  bool operator ==(Object other) =>
      other is PhoneTask &&
      other.taskId == taskId &&
      other.rootTaskId == rootTaskId &&
      other.displayId == displayId &&
      other.component == component &&
      other.bounds == bounds &&
      other.isVisible == isVisible &&
      other.zOrder == zOrder &&
      other.windowingMode == windowingMode &&
      other.rootActivityType == rootActivityType;
  @override
  int get hashCode => Object.hash(taskId, rootTaskId, displayId, component, bounds, isVisible, zOrder, windowingMode, rootActivityType);
  @override
  String toString() => 'PhoneTask($taskId $component $bounds visible=$isVisible z=$zOrder)';
}

/// One `* Task{...}` line of `dumpsys activity activities`. Its `A=` field is the task affinity,
/// not the package, so details are joined to tasks by id only.
class TaskDetail {
  const TaskDetail({
    required this.taskId,
    required this.rootTaskId,
    required this.displayId,
    required this.activityType,
    required this.windowingMode,
    required this.isVisible,
  });

  final int taskId;

  /// Null for root tasks.
  final int? rootTaskId;
  final int displayId;
  final TaskActivityType? activityType;
  final TaskWindowingMode? windowingMode;
  final bool? isVisible;
}

abstract final class PhoneTaskParser {
  /// Tasks with a real component, in listing order (top of each display first). Lines that do not
  /// parse are skipped.
  static List<PhoneTask> parseStackList(String text) {
    final tasks = <PhoneTask>[];
    ({int id, int display, int order})? root;
    final rootsPerDisplay = <int, int>{};
    for (final raw in splitLines(text)) {
      final line = raw.replaceFirst(RegExp(r'^ +'), '');
      if (line.startsWith('RootTask ')) {
        root = null;
        final fields = _keyValues(line);
        final id = fields['id'] == null ? null : strictInt(fields['id']!);
        final display = fields['displayId'] == null ? null : strictInt(fields['displayId']!);
        if (id == null || display == null || display < 0) continue;
        final order = rootsPerDisplay[display] ?? 0;
        rootsPerDisplay[display] = order + 1;
        root = (id: id, display: display, order: order);
      } else if (line.startsWith('taskId=') && root != null) {
        final task = _parseTaskLine(line, root);
        if (task != null) tasks.add(task);
      }
    }
    return tasks;
  }

  /// Root (2-space) and child (4-space) `* Task{` lines inside `Display #N` sections. The deeper
  /// repeats `dumpsys` prints further down are ignored.
  static List<TaskDetail> parseDumpsysActivities(String text) {
    final details = <TaskDetail>[];
    int? display;
    for (final raw in splitLines(text)) {
      if (raw.startsWith('Display #')) {
        display = strictInt(leadingDigits(raw.substring('Display #'.length)));
        continue;
      }
      if (display == null) continue;
      var indent = 0;
      while (indent < raw.length && raw.codeUnitAt(indent) == 0x20) {
        indent++;
      }
      final line = raw.substring(indent);
      if (!((indent == 2 || indent == 4) && line.startsWith('* Task{'))) {
        if (indent < 2) break;
        continue;
      }
      final hash = line.indexOf('#');
      if (hash < 0) continue;
      final id = strictInt(leadingDigits(line.substring(hash + 1)));
      if (id == null) continue;
      final fields = _keyValues(line);
      final visible = fields['visible'];
      details.add(TaskDetail(
        taskId: id,
        rootTaskId: fields['rootTaskId'] == null ? null : strictInt(fields['rootTaskId']!),
        displayId: (fields['displayId'] == null ? null : strictInt(fields['displayId']!)) ?? display,
        activityType: TaskActivityType.fromRaw(fields['type']),
        windowingMode: TaskWindowingMode.fromRaw(fields['mode']),
        isVisible: visible == null ? null : visible == 'true',
      ));
    }
    return details;
  }

  /// Adds each task's windowing mode and its root's activity type.
  static List<PhoneTask> merge(List<PhoneTask> tasks, List<TaskDetail> details) {
    final byId = <int, TaskDetail>{};
    for (final d in details) {
      byId.putIfAbsent(d.taskId, () => d);
    }
    return [
      for (final t in tasks)
        PhoneTask(
          taskId: t.taskId,
          rootTaskId: t.rootTaskId,
          displayId: t.displayId,
          component: t.component,
          bounds: t.bounds,
          isVisible: t.isVisible,
          zOrder: t.zOrder,
          windowingMode: byId[t.taskId]?.windowingMode,
          rootActivityType: byId[t.rootTaskId]?.activityType ?? byId[t.taskId]?.activityType,
        ),
    ];
  }

  static PhoneTask? _parseTaskLine(String line, ({int id, int display, int order}) root) {
    final body = line.substring('taskId='.length);
    final colon = body.indexOf(':');
    if (colon < 0) return null;
    final id = strictInt(body.substring(0, colon));
    if (id == null || id <= 0) return null;
    final rest = body.substring(colon + 1).replaceFirst(RegExp(r'^ +'), '');
    final space = rest.indexOf(' ');
    final component = space < 0 ? rest : rest.substring(0, space);
    if (!AndroidName.isValidComponent(component)) return null;
    final fields = _keyValues(rest);
    final boundsText = fields['bounds'];
    final bounds = boundsText == null ? null : PixelRect.parseBracketed(boundsText);
    if (bounds == null) return null;
    return PhoneTask(
      taskId: id,
      rootTaskId: root.id,
      displayId: root.display,
      component: component,
      bounds: bounds,
      isVisible: fields['visible'] == 'true',
      zOrder: root.order,
    );
  }

  /// `key=value` tokens separated by spaces (or a trailing `}`); the first occurrence wins.
  static Map<String, String> _keyValues(String line) {
    final out = <String, String>{};
    for (final token in line.split(' ')) {
      if (token.isEmpty) continue;
      final eq = token.indexOf('=');
      if (eq < 0) continue;
      final key = token.substring(0, eq);
      var value = token.substring(eq + 1);
      while (value.endsWith('}') || value.endsWith(',')) {
        value = value.substring(0, value.length - 1);
      }
      out.putIfAbsent(key, () => value);
    }
    return out;
  }
}

/// The PC Mode task poll: `cmd activity stack list` and the filtered `dumpsys` Task lines in one
/// `adb shell` round trip, separated by `marker`.
abstract final class PhoneTaskSnapshot {
  static const marker = '@@CONDUIT-TASK-MODES@@';

  static List<PhoneTask> parse(String output) {
    final i = output.indexOf(marker);
    if (i < 0) return PhoneTaskParser.parseStackList(output);
    final tasks = PhoneTaskParser.parseStackList(output.substring(0, i));
    final details = PhoneTaskParser.parseDumpsysActivities(output.substring(i + marker.length));
    return PhoneTaskParser.merge(tasks, details);
  }
}

/// Which tasks on the PC Mode display are user windows.
abstract final class PcModeTasks {
  /// Conduit's desktop (wallpaper, clock, status pill) that sits fullscreen behind the freeform windows.
  static const desktopComponent = 'com.conduit.companion/com.conduit.companion.DesktopActivity';

  /// Conduit's launch-with-bounds trampoline. It finishes at once but can show up for one poll.
  static const launchTrampolineComponent = 'com.conduit.companion/com.conduit.companion.DesktopLaunchActivity';

  /// App windows on `display`, top first. Leaves out the desktop, the launch trampoline, launcher
  /// (home) tasks, and tasks whose windowing mode is known and not freeform or fullscreen.
  static List<PhoneTask> windows(List<PhoneTask> tasks, int display) {
    final out = tasks
        .where((t) => t.displayId == display)
        .where((t) => t.component != desktopComponent && t.component != launchTrampolineComponent)
        .where((t) => t.rootActivityType != TaskActivityType.home && t.rootActivityType != TaskActivityType.recents)
        .where((t) {
      final mode = t.windowingMode;
      return mode == null || mode == TaskWindowingMode.freeform || mode == TaskWindowingMode.fullscreen;
    }).toList();
    // Stable sort by z-order (Swift's sort is not guaranteed stable, but listing order is z-order).
    final indexed = out.asMap().entries.toList()
      ..sort((a, b) {
        final c = a.value.zOrder.compareTo(b.value.zOrder);
        return c != 0 ? c : a.key.compareTo(b.key);
      });
    return [for (final e in indexed) e.value];
  }
}

/// Last line of `cmd package resolve-activity --brief ... <package>`, e.g. `com.android.settings/.Settings`.
abstract final class LauncherComponent {
  static String? parse(String output, String package) {
    final lines = splitLines(output);
    if (lines.isEmpty) return null;
    final last = lines.last.trim();
    if (!AndroidName.isValidComponent(last) || AndroidName.packageOfComponent(last) != package) return null;
    return last;
  }
}

enum DisplayWindowingMode {
  fullscreen(1),
  freeform(5);

  const DisplayWindowingMode(this.value);
  final int value;

  /// `display windowing mode=freeform for displayId=50`.
  static ({TaskWindowingMode mode, int displayId})? parseReply(String reply) {
    const mKey = 'display windowing mode=', dKey = ' for displayId=';
    final m = reply.indexOf(mKey);
    final d = reply.indexOf(dKey);
    if (m < 0 || d < 0 || m + mKey.length > d) return null;
    final mode = TaskWindowingMode.fromRaw(reply.substring(m + mKey.length, d));
    final id = strictInt(leadingDigits(reply.substring(d + dKey.length)));
    if (mode == null || id == null) return null;
    return (mode: mode, displayId: id);
  }
}

/// `dumpsys SurfaceFlinger` lines `Display <id> (virtual, "scrcpy")` and
/// `layerFilter={layerStack=<n> ...}`. `screencap -d` wants the SurfaceFlinger id, and a virtual
/// display's layer stack equals its logical display id. SurfaceFlinger ids exceed Dart's signed
/// 64-bit range, so they are kept as decimal strings.
abstract final class SurfaceFlingerDisplays {
  static Map<int, String> parse(String text) {
    final out = <int, String>{};
    String? current;
    for (final raw in splitLines(text)) {
      final line = raw.replaceFirst(RegExp(r'^ +'), '');
      if (line.startsWith('Display ')) {
        final rest = line.substring('Display '.length);
        final digits = leadingDigits(rest);
        current = digits.isNotEmpty && digits.length <= 20 && rest.substring(digits.length).startsWith(' (') ? digits : null;
      } else if (current != null) {
        final r = line.indexOf('layerStack=');
        if (r < 0) continue;
        final stack = strictInt(leadingDigits(line.substring(r + 'layerStack='.length)));
        if (stack != null) out.putIfAbsent(stack, () => current!);
        current = null;
      }
    }
    return out;
  }
}

/// `[V] volume is 7 in range [0..15]` from `cmd media_session volume --stream 3 --get`.
class MediaVolume {
  const MediaVolume({required this.level, required this.min, required this.max});

  final int level;
  final int min;
  final int max;

  static MediaVolume? parse(String output) {
    for (final line in splitLines(output).reversed) {
      final r = line.indexOf('volume is ');
      if (r < 0) continue;
      final rest = line.substring(r + 'volume is '.length);
      final inRange = rest.indexOf(' in range [');
      final dots = rest.indexOf('..');
      final close = rest.lastIndexOf(']');
      if (inRange < 0 || dots < 0 || close < 0) return null;
      if (inRange + ' in range ['.length > dots || dots + 2 > close) return null;
      final level = strictInt(rest.substring(0, inRange));
      final lo = strictInt(rest.substring(inRange + ' in range ['.length, dots));
      final hi = strictInt(rest.substring(dots + 2, close));
      if (level == null || lo == null || hi == null || lo > level || level > hi) return null;
      return MediaVolume(level: level, min: lo, max: hi);
    }
    return null;
  }

  @override
  bool operator ==(Object other) => other is MediaVolume && other.level == level && other.min == min && other.max == max;
  @override
  int get hashCode => Object.hash(level, min, max);
  @override
  String toString() => 'MediaVolume($level in $min..$max)';
}

/// Checks that bytes start like a real PNG before they go to the clipboard (port of PngProbe.swift):
/// the 8-byte signature, then an IHDR chunk of length 13 with sane dimensions.
abstract final class PngProbe {
  static const signature = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
  static const minimumLength = 33;

  static ({int width, int height})? dimensions(List<int> data) {
    if (data.length < minimumLength) return null;
    for (var i = 0; i < 8; i++) {
      if (data[i] != signature[i]) return null;
    }
    int be(int o) => (data[o] << 24) | (data[o + 1] << 16) | (data[o + 2] << 8) | data[o + 3];
    if (be(8) != 13) return null;
    if (data[12] != 0x49 || data[13] != 0x48 || data[14] != 0x44 || data[15] != 0x52) return null;
    final w = be(16), h = be(20);
    if (w < 1 || w > 16384 || h < 1 || h > 16384) return null;
    return (width: w, height: h);
  }
}
