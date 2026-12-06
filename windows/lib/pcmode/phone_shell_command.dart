// Port of Helpers/PhoneShellCommand.swift: builds the `adb shell` commands PC Mode and App Windows
// send to the phone. No I/O.
//
// `adb shell` joins its arguments into one string that the phone's `sh` parses, so every value
// placed in a command is a validated integer, a validated package or component name, or a
// constant. Free text never reaches these builders. Window-manager commands call `cmd activity` /
// `cmd window` directly: the `am` wrapper script costs about 30 ms per call on the phone.

import 'phone_tasks.dart';

class PhoneShellCommandFailure implements Exception {
  const PhoneShellCommandFailure(this.what);
  final String what;
  @override
  bool operator ==(Object other) => other is PhoneShellCommandFailure && other.what == what;
  @override
  int get hashCode => what.hashCode;
  @override
  String toString() => 'Invalid $what';
}

/// Global settings PC Mode may change, each journaled and restored.
enum GlobalSetting {
  enableFreeformSupport('enable_freeform_support'),

  /// Forces system decorations (and vivo's launcher) onto every public display. vivo's launcher
  /// crash-loops on such a display larger than 1080p, which breaks gesture navigation on the
  /// phone, so PC Mode turns this off for its session.
  forceDesktopModeOnExternalDisplays('force_desktop_mode_on_external_displays');

  const GlobalSetting(this.raw);
  final String raw;

  static GlobalSetting? fromRaw(String raw) {
    for (final s in values) {
      if (s.raw == raw) return s;
    }
    return null;
  }
}

/// Android `KeyEvent` codes sent with `input keyevent`.
enum NavigationKey {
  home(3),
  back(4),
  volumeUp(24),
  volumeDown(25),

  /// KEYCODE_APP_SWITCH: Recents.
  appSwitch(187);

  const NavigationKey(this.code);
  final int code;
}

/// A window `raise` brings forward.
class RaiseTarget {
  const RaiseTarget({required this.component, required this.taskId, this.bounds});

  /// Launcher activity of the app, or the task's base activity when it has none.
  final String component;
  final int taskId;

  /// Where the window was before it was raised; null leaves it where Android puts it.
  final PixelRect? bounds;

  @override
  bool operator ==(Object other) => other is RaiseTarget && other.component == component && other.taskId == taskId && other.bounds == bounds;
  @override
  int get hashCode => Object.hash(component, taskId, bounds);
}

abstract final class PhoneShellCommand {
  /// Most resizes batched into one shell call.
  static const maxResizeBatch = 16;
  static const int32Max = 2147483647;

  /// The Conduit desktop shown behind PC Mode windows (G7). Relaunching it is "show desktop".
  static const desktopComponent = 'com.conduit.companion/.DesktopActivity';

  /// Conduit's launch-with-bounds trampoline. It is guarded by `android.permission.DUMP`, so only
  /// the adb shell can start it; it opens the app as a freeform window on its own display.
  static const launchTrampolineComponent = 'com.conduit.companion/.DesktopLaunchActivity';

  // MARK: Tasks

  /// Root and task lines of `stack list` (its per-root configuration lines would push the output
  /// past 16 KiB), then the marker, then the root and child `Task{` lines of `dumpsys`.
  static const taskSnapshot = [
    "cmd activity stack list | grep -E '^RootTask |^ +taskId='; echo ${PhoneTaskSnapshot.marker};"
        " dumpsys activity activities | grep -E '^Display #|^ {2,4}[*] Task[{]'",
  ];

  static List<String> launch({required String component, required int display, required DisplayWindowingMode windowingMode}) => [
        'cmd', 'activity', 'start-activity', '--display', _displayArg(display), //
        '--windowingMode', '${windowingMode.value}', '-n', _componentArg(component),
      ];

  /// Relaunching a task's launcher activity brings that task to the front.
  static List<String> focus({required String component, required int display}) =>
      ['cmd', 'activity', 'start-activity', '--display', _displayArg(display), '-n', _componentArg(component)];

  /// Brings an app's existing window to the front. The intent has the same action, category and
  /// component as the trampoline's launch, so Android reuses that task instead of stacking a
  /// second root activity on it.
  static List<String> focusLauncher({required String component, required int display}) => [
        'cmd', 'activity', 'start-activity', '--display', _displayArg(display), '-a', 'android.intent.action.MAIN', //
        '-c', 'android.intent.category.LAUNCHER', '-n', _componentArg(component),
      ];

  /// Opens `package` through Conduit's trampoline on `display`, as a freeform window at `bounds`
  /// (all four edges, non-negative) or at the phone's cascade position when `bounds` is null.
  static List<String> launchWithBounds({required String package, required int display, PixelRect? bounds}) {
    if (!AndroidName.isValidPackage(package)) throw const PhoneShellCommandFailure('package');
    final tokens = [
      'cmd', 'activity', 'start-activity', '--display', _displayArg(display), //
      '-n', launchTrampolineComponent, '--es', 'conduit.package', package,
    ];
    if (bounds != null) {
      if (bounds.left < 0 || bounds.top < 0) throw const PhoneShellCommandFailure('bounds');
      tokens.addAll([
        '--ei', 'conduit.left', '${bounds.left}', '--ei', 'conduit.top', '${bounds.top}', //
        '--ei', 'conduit.right', '${bounds.right}', '--ei', 'conduit.bottom', '${bounds.bottom}',
      ]);
    }
    return tokens;
  }

  static List<String> showDesktop({required int display}) => focus(component: desktopComponent, display: display);

  /// Most windows one `desktopToFront` call raises (two commands each, within `maxResizeBatch`).
  static const maxRaise = 7;

  /// Brings Conduit's home desktop to the front, which hides every window (or recreates the desktop
  /// as the display's home when it is gone), then raises `targets` in order, bottom first.
  static List<String> desktopToFront({required int display, required List<RaiseTarget> raising}) {
    if (raising.length > maxRaise) throw const PhoneShellCommandFailure('window count');
    final tokens = startDesktop(display: display);
    for (final target in raising) {
      tokens.add(';');
      tokens.addAll(raise(target, display: display));
    }
    return tokens;
  }

  /// Brings a window to the front with its launcher intent, then puts its bounds back. OriginOS
  /// moves a freeform window by about 120 px whenever an intent brings it forward. Bounds with a
  /// negative edge are not re-sent, since `task resize` refuses them.
  static List<String> raise(RaiseTarget target, {required int display}) {
    final tokens = focusLauncher(component: target.component, display: display);
    final b = target.bounds;
    if (b != null && b.left >= 0 && b.top >= 0) {
      tokens.add(';');
      tokens.addAll(['cmd', 'activity', 'task', 'resize', _taskArg(target.taskId), '${b.left}', '${b.top}', '${b.right}', '${b.bottom}']);
    }
    return tokens;
  }

  /// Starts Conduit's desktop as the display's home (`--activityType 2`): it stays behind the app
  /// windows and has no caption bar.
  static List<String> startDesktop({required int display}) =>
      ['cmd', 'activity', 'start-activity', '--display', _displayArg(display), '--activityType', '2', '-n', desktopComponent];

  /// Several `task resize` commands in one shell call. Bounds must be non-negative.
  static List<String> resize(List<({int taskId, PixelRect bounds})> entries) {
    if (entries.isEmpty || entries.length > maxResizeBatch) throw const PhoneShellCommandFailure('resize batch size');
    final tokens = <String>[];
    for (var i = 0; i < entries.length; i++) {
      final e = entries[i];
      if (e.bounds.left < 0 || e.bounds.top < 0) throw const PhoneShellCommandFailure('bounds');
      if (i > 0) tokens.add(';');
      tokens.addAll([
        'cmd', 'activity', 'task', 'resize', _taskArg(e.taskId), //
        '${e.bounds.left}', '${e.bounds.top}', '${e.bounds.right}', '${e.bounds.bottom}',
      ]);
    }
    return tokens;
  }

  /// Fallback for apps whose task ignores `resize`: mark it resizeable (mode 2).
  static List<String> makeResizeable({required int taskId}) => ['cmd', 'activity', 'task', 'resizeable', _taskArg(taskId), '2'];

  /// Closes a task by removing its root task.
  static List<String> close({required int rootTaskId}) => ['cmd', 'activity', 'stack', 'remove', _taskArg(rootTaskId)];

  static List<String> key(NavigationKey key, {required int display}) =>
      ['input', '-d', _displayArg(display), 'keyevent', '${key.code}'];

  static List<String> resolveLauncher({required String package}) {
    if (!AndroidName.isValidPackage(package)) throw const PhoneShellCommandFailure('package');
    return [
      'cmd', 'package', 'resolve-activity', '--brief', '-a', 'android.intent.action.MAIN', //
      '-c', 'android.intent.category.LAUNCHER', package,
    ];
  }

  // MARK: Displays

  static List<String> setDisplayWindowingMode({required int display, required DisplayWindowingMode mode}) =>
      ['cmd', 'window', 'set-display-windowing-mode', '-d', _displayArg(display), '${mode.value}'];

  static List<String> getDisplayWindowingMode({required int display}) =>
      ['cmd', 'window', 'get-display-windowing-mode', '-d', _displayArg(display)];

  /// Apps that lock their orientation get letterboxed instead of rotating the whole display.
  static List<String> ignoreOrientationRequests({required int display}) =>
      ['cmd', 'window', 'set-ignore-orientation-request', '-d', _displayArg(display), 'true'];

  /// `Display <id> (...)` and `layerFilter=` lines, for `SurfaceFlingerDisplays.parse`.
  static const surfaceFlingerDisplays = ["dumpsys SurfaceFlinger | grep -E '^Display [0-9]+ [(]|layerFilter='"];

  /// Full `adb` arguments (this one runs under `exec-out`, not `shell`): a PNG on stdout.
  static List<String> screencapExecOut(String surfaceFlingerId) {
    if (!RegExp(r'^[0-9]{1,20}$').hasMatch(surfaceFlingerId)) throw const PhoneShellCommandFailure('display id');
    return ['exec-out', 'screencap', '-d', surfaceFlingerId, '-p'];
  }

  /// Full `adb` arguments for the phone's own screen (display 0) as a PNG on stdout.
  static const screencapMainDisplayExecOut = ['exec-out', 'screencap', '-p'];

  static const displayPowerOff = ['cmd', 'display', 'power-off', '0'];

  /// Android 16 replaced `power-on` with `power-reset`.
  static const displayPowerReset = ['cmd', 'display', 'power-reset', '0'];
  static const displayPowerOnLegacy = ['cmd', 'display', 'power-on', '0'];

  // MARK: Settings, volume, identity

  static List<String> getGlobal(GlobalSetting setting) => ['settings', 'get', 'global', setting.raw];

  static List<String> putGlobal(GlobalSetting setting, int value) {
    if (value < 0 || value > 1000000) throw const PhoneShellCommandFailure('setting value');
    return ['settings', 'put', 'global', setting.raw, '$value'];
  }

  static List<String> deleteGlobal(GlobalSetting setting) => ['settings', 'delete', 'global', setting.raw];

  static const serialNumber = ['getprop', 'ro.serialno'];
  static const mediaVolumeGet = ['cmd', 'media_session', 'volume', '--stream', '3', '--get'];

  /// `cmd media_session volume --set` is ignored on some routes (Bluetooth A2DP); keys always work.
  static List<String> volumeKey({required bool up}) => ['input', 'keyevent', up ? '24' : '25'];

  // MARK: Validation

  static String _displayArg(int display) {
    if (display < 0 || display > int32Max) throw const PhoneShellCommandFailure('display id');
    return '$display';
  }

  static String _taskArg(int id) {
    if (id < 1 || id > int32Max) throw const PhoneShellCommandFailure('task id');
    return '$id';
  }

  static String _componentArg(String component) {
    if (!AndroidName.isValidComponent(component)) throw const PhoneShellCommandFailure('component');
    return component;
  }
}
