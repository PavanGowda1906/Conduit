// Port of PhoneTaskClient.swift: reads and drives the tasks on a PC Mode / App Window virtual
// display, plus the Quick Settings phone controls. Every command is a validated PhoneShellCommand /
// PhoneSystemCommand sent with `adb -s <serial>`; resizes coalesce so only the latest layout is
// sent while one is in flight.

import 'dart:typed_data';

import 'phone_shell.dart';
import 'phone_shell_command.dart';
import 'phone_system_controls.dart';
import 'phone_tasks.dart';

class PhoneTaskClient {
  PhoneTaskClient(this.shell);

  final PhoneShell shell;
  final Map<String, String> _launcherCache = {};
  bool _resizeInFlight = false;
  ({String serial, List<({int taskId, PixelRect bounds})> entries})? _pendingResize;

  /// Stack list plus windowing modes in one round trip.
  Future<List<PhoneTask>> snapshot(String serial) async {
    final out = await shell.run(serial, PhoneShellCommand.taskSnapshot, outputLimit: 128 * 1024, checkRefusal: false);
    return PhoneTaskSnapshot.parse(out);
  }

  Future<void> launch(String serial, String package, int display, {DisplayWindowingMode mode = DisplayWindowingMode.freeform}) async {
    final component = await _launcherComponent(serial, package);
    await shell.run(serial, PhoneShellCommand.launch(component: component, display: display, windowingMode: mode));
  }

  /// Opens `package` through Conduit's trampoline as a freeform window at `bounds` (or the phone's
  /// cascade position).
  Future<void> launchWithBounds(String serial, String package, int display, PixelRect? bounds) =>
      shell.run(serial, PhoneShellCommand.launchWithBounds(package: package, display: display, bounds: bounds));

  /// Brings one window to the front with its app's launcher intent (or the MAIN/LAUNCHER intent on
  /// the task's base component), so Android reuses the task; its bounds are sent again in the same
  /// call, because OriginOS shifts a window it brings forward.
  Future<void> focusWindow(String serial, PhoneTask window, int display) async {
    final target = await _raiseTarget(serial, window);
    await shell.run(serial, PhoneShellCommand.raise(target, display: display));
  }

  /// Minimize: the desktop comes to the front (hiding every window), then `raising` (top first)
  /// come back above it at their bounds. One shell call.
  Future<void> minimize(String serial, int display, List<PhoneTask> raising) async {
    final targets = await _raiseTargets(serial, raising);
    await shell.run(serial, PhoneShellCommand.desktopToFront(display: display, raising: targets), timeout: const Duration(seconds: 8));
  }

  /// Home ("show desktop") and the repair when the desktop vanished or came back as a standard
  /// task: closes any Conduit desktop on `display` that is not the display's home, then starts the
  /// desktop as home and raises `raising` (top first) above it again.
  Future<void> restoreDesktop(String serial, int display, {List<PhoneTask> raising = const []}) async {
    final strays = (await snapshot(serial))
        .where((t) =>
            t.component == PcModeTasks.desktopComponent &&
            t.displayId == display &&
            t.rootActivityType != null &&
            t.rootActivityType != TaskActivityType.home)
        .map((t) => t.rootTaskId)
        .toSet();
    for (final root in strays) {
      await shell.run(serial, PhoneShellCommand.close(rootTaskId: root));
    }
    final targets = await _raiseTargets(serial, raising);
    await shell.run(serial, PhoneShellCommand.desktopToFront(display: display, raising: targets), timeout: const Duration(seconds: 8));
  }

  Future<void> showDesktop(String serial, int display) => restoreDesktop(serial, display);

  /// Windows to raise, bottom first (`windows` is top first), at most one call's worth.
  Future<List<RaiseTarget>> _raiseTargets(String serial, List<PhoneTask> windows) async {
    final out = <RaiseTarget>[];
    for (final w in windows.take(PhoneShellCommand.maxRaise).toList().reversed) {
      out.add(await _raiseTarget(serial, w));
    }
    return out;
  }

  Future<RaiseTarget> _raiseTarget(String serial, PhoneTask window) async {
    final package = window.package;
    if (AndroidName.isValidPackage(package)) {
      final launcher = await _resolveLauncherComponent(serial, package);
      if (launcher != null) return RaiseTarget(component: launcher, taskId: window.taskId, bounds: window.bounds);
    }
    if (!AndroidName.isValidComponent(window.component)) {
      throw PhoneShellError.failed("${package.isEmpty ? 'This window' : package} can't be brought to the front");
    }
    return RaiseTarget(component: window.component, taskId: window.taskId, bounds: window.bounds);
  }

  /// Fallback for a task that ignored `task resize`.
  Future<void> makeResizeable(String serial, int taskId) => shell.run(serial, PhoneShellCommand.makeResizeable(taskId: taskId));

  Future<void> close(String serial, int rootTaskId) => shell.run(serial, PhoneShellCommand.close(rootTaskId: rootTaskId));

  /// Back, Home, Recents or a volume key on `display` (`input -d <id> keyevent <code>`).
  Future<void> sendKey(String serial, NavigationKey key, int display) =>
      shell.run(serial, PhoneShellCommand.key(key, display: display), timeout: const Duration(seconds: 3));

  /// The phone's own screen off (`cmd display power-off 0`) or back on (`power-reset 0`; phones
  /// before Android 16 only know `power-on 0`, G9). Mirroring keeps streaming either way.
  Future<void> setMainDisplayPower(String serial, {required bool on}) async {
    if (!on) {
      await shell.run(serial, PhoneShellCommand.displayPowerOff);
      return;
    }
    try {
      await shell.run(serial, PhoneShellCommand.displayPowerReset);
    } on PhoneShellError catch (e) {
      if (e.kind != 'failed') rethrow;
      await shell.run(serial, PhoneShellCommand.displayPowerOnLegacy);
    }
  }

  /// A PNG of `display` (null: the phone's own screen) in memory: `screencap -p` over `exec-out`,
  /// through the display's SurfaceFlinger id for a virtual display (G8). Null unless adb exited
  /// cleanly with a complete PNG. Never logged or written to disk.
  Future<Uint8List?> capturePng(String serial, int? display, {required int maxBytes}) async {
    final List<String> command;
    if (display != null && display != 0) {
      String listing;
      try {
        listing = await shell.run(serial, PhoneShellCommand.surfaceFlingerDisplays, outputLimit: 64 * 1024, checkRefusal: false);
      } on PhoneShellError {
        return null;
      }
      final sfId = SurfaceFlingerDisplays.parse(listing)[display];
      if (sfId == null) return null;
      command = PhoneShellCommand.screencapExecOut(sfId);
    } else {
      command = PhoneShellCommand.screencapMainDisplayExecOut;
    }
    final data = await shell.execData(serial, command, timeout: const Duration(seconds: 6), maxBytes: maxBytes);
    if (data == null || PngProbe.dimensions(data) == null) return null;
    return data;
  }

  /// Display setup right after scrcpy reports it: locked-orientation apps letterbox instead of
  /// rotating the display, the display defaults to freeform (only then does vivo honour the
  /// desktop's launch bounds), and Conduit's desktop starts as the display's home.
  Future<void> prepareDesktop(String serial, int display) async {
    await shell.run(serial, PhoneShellCommand.ignoreOrientationRequests(display: display));
    await shell.run(serial, PhoneShellCommand.setDisplayWindowingMode(display: display, mode: DisplayWindowingMode.freeform));
    await shell.run(serial, PhoneShellCommand.startDesktop(display: display));
  }

  /// Closes Conduit desktop tasks on `display` (all displays when null).
  Future<void> removeDesktops(String serial, int? display) async {
    final roots = (await snapshot(serial))
        .where((t) => t.component == PcModeTasks.desktopComponent && (display == null || t.displayId == display))
        .map((t) => t.rootTaskId)
        .toSet();
    for (final root in roots) {
      await shell.run(serial, PhoneShellCommand.close(rootTaskId: root));
    }
  }

  // MARK: Quick Settings phone controls

  Future<PhoneSystemState> systemState(String serial) async =>
      PhoneSystemState.parse(await shell.run(serial, PhoneSystemCommand.read, checkRefusal: false));

  /// Bluetooth and airplane mode answer only once the radios have switched.
  Future<void> setSystemToggle(String serial, PhoneSystemToggle toggle, {required bool on}) =>
      shell.run(serial, PhoneSystemCommand.set(toggle, on: on), timeout: const Duration(seconds: 10));

  /// The phone's IPv4 addresses (read-only `ip -4 -o addr show`).
  Future<List<String>> ipv4Addresses(String serial) async =>
      parseIpv4Addresses(await shell.run(serial, PhoneSystemCommand.addresses, checkRefusal: false));

  Future<void> setRinger(String serial, PhoneRingerMode mode) => shell.run(serial, PhoneSystemCommand.setRinger(mode));

  Future<MediaVolume?> volume(String serial) async {
    try {
      return MediaVolume.parse(await shell.run(serial, PhoneShellCommand.mediaVolumeGet, timeout: const Duration(seconds: 3)));
    } on PhoneShellError {
      return null;
    }
  }

  Future<void> volumeKey(String serial, {required bool up}) =>
      shell.run(serial, PhoneShellCommand.volumeKey(up: up), timeout: const Duration(seconds: 3));

  /// Sends `entries` as one shell call. While a call is in flight, newer requests replace older
  /// pending ones, so a burst of layout changes costs at most two round trips.
  Future<void> resize(String serial, List<({int taskId, PixelRect bounds})> entries) async {
    PhoneShellCommand.resize(entries); // validates before queueing
    _pendingResize = (serial: serial, entries: entries);
    if (_resizeInFlight) return;
    _resizeInFlight = true;
    try {
      while (_pendingResize != null) {
        final next = _pendingResize!;
        _pendingResize = null;
        await shell.run(next.serial, PhoneShellCommand.resize(next.entries));
      }
    } finally {
      _resizeInFlight = false;
    }
  }

  Future<String> _launcherComponent(String serial, String package) async {
    final c = await _resolveLauncherComponent(serial, package);
    if (c == null) throw PhoneShellError.failed('$package has no launcher activity');
    return c;
  }

  /// Null when the phone resolves no launcher activity for `package`. Hits are cached.
  Future<String?> _resolveLauncherComponent(String serial, String package) async {
    final cached = _launcherCache[package];
    if (cached != null) return cached;
    final out = await shell.run(serial, PhoneShellCommand.resolveLauncher(package: package));
    final component = LauncherComponent.parse(out, package);
    if (component != null) _launcherCache[package] = component;
    return component;
  }
}
