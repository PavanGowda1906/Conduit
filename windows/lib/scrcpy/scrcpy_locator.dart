// Finds the scrcpy client (port of ScrcpySessionManager.locateScrcpy/locateServer) and builds its
// process environment. Order: `CONDUIT_SCRCPY`, the Windows bundle `<exe dir>\scrcpy\scrcpy.exe`,
// the patched macOS dev client from the sibling conduit-v2-pixel checkout (with its matching
// `scrcpy-server`), Homebrew, then PATH. adb always comes from Conduit's own located adb (`ADB`),
// so scrcpy never starts a second adb server of a different version.

import 'dart:io';

class ScrcpyExecutable {
  const ScrcpyExecutable({required this.path, this.serverPath, this.adbFallback, this.supportsRuntimeRotation = false});

  final String path;

  /// The server jar matching the client (`SCRCPY_SERVER_PATH`), when it sits next to it.
  final String? serverPath;

  /// `adb(.exe)` shipped next to scrcpy (the Windows zip), used only if Conduit found no adb.
  final String? adbFallback;

  /// The patched client (`scrcpy-conduit`) rotates its camera window on SIGUSR1/SIGUSR2. Signals
  /// do not exist on Windows, so the Windows builds always relaunch instead.
  final bool supportsRuntimeRotation;

  @override
  String toString() => path;
}

abstract final class ScrcpyLocator {
  static String _dirOf(String path) {
    final i = path.lastIndexOf(RegExp(r'[\\/]'));
    return i <= 0 ? path : path.substring(0, i);
  }

  /// Candidate executables in priority order, for the given platform facts (pure, unit-tested).
  static List<String> candidates({required Map<String, String> environment, required String resolvedExecutable, required bool windows}) {
    final sep = windows ? '\\' : '/';
    final exeDir = _dirOf(resolvedExecutable);
    final home = environment['HOME'] ?? environment['USERPROFILE'] ?? '';
    final pathDirs = (environment['PATH'] ?? environment['Path'] ?? '').split(windows ? ';' : ':').where((d) => d.isNotEmpty);
    final name = windows ? 'scrcpy.exe' : 'scrcpy';
    return [
      if ((environment['CONDUIT_SCRCPY'] ?? '').isNotEmpty) environment['CONDUIT_SCRCPY']!,
      '$exeDir${sep}scrcpy$sep$name',
      if (!windows) ...[
        '$home/Developer/conduit-v2-pixel/macos/.build/scrcpy/scrcpy-conduit',
        '/opt/homebrew/bin/scrcpy',
        '/usr/local/bin/scrcpy',
      ],
      for (final d in pathDirs) '$d$sep$name',
    ];
  }

  static ScrcpyExecutable? locate({
    Map<String, String>? environment,
    String? resolvedExecutable,
    bool? windows,
    bool Function(String path)? exists,
  }) {
    final env = environment ?? Platform.environment;
    final win = windows ?? Platform.isWindows;
    final isFile = exists ?? (p) => File(p).existsSync();
    for (final c in candidates(environment: env, resolvedExecutable: resolvedExecutable ?? Platform.resolvedExecutable, windows: win)) {
      if (!isFile(c)) continue;
      final dir = _dirOf(c);
      final sep = win ? '\\' : '/';
      final server = '$dir${sep}scrcpy-server';
      final adb = '$dir$sep${win ? 'adb.exe' : 'adb'}';
      // Homebrew's client has its server compiled in under share/scrcpy.
      String? brewServer;
      if (!isFile(server) && !win) {
        final prefix = _dirOf(dir);
        final s = '$prefix/share/scrcpy/scrcpy-server';
        if (isFile(s)) brewServer = s;
      }
      return ScrcpyExecutable(
        path: c,
        serverPath: isFile(server) ? server : brewServer,
        adbFallback: isFile(adb) ? adb : null,
        supportsRuntimeRotation: !win && c.endsWith('scrcpy-conduit'),
      );
    }
    return null;
  }

  /// The child environment: the parent's, minus `SDL_MAC_BACKGROUND_APP` (setting it hides scrcpy
  /// windows behind other apps and blocks focus on macOS), plus `ADB` and `SCRCPY_SERVER_PATH`.
  /// Pass it with `includeParentEnvironment: false` so the removal sticks.
  static Map<String, String> environment({
    required Map<String, String> parent,
    String? adbPath,
    String? serverPath,
    required bool windows,
    bool? linux,
  }) {
    final env = Map<String, String>.of(parent)..remove('SDL_MAC_BACKGROUND_APP');
    if (adbPath != null) env['ADB'] = adbPath;
    if (serverPath != null) env['SCRCPY_SERVER_PATH'] = serverPath;
    // Linux: scrcpy windows are X11 clients (XWayland on a Wayland session) so PC Mode / App
    // Windows can place them and Mirror Mode hotkeys can see them in front. A driver the user set
    // explicitly wins.
    if ((linux ?? Platform.isLinux) &&
        (env['DISPLAY'] ?? '').isNotEmpty &&
        (env['SDL_VIDEODRIVER'] ?? '').isEmpty &&
        (env['SDL_VIDEO_DRIVER'] ?? '').isEmpty) {
      env['SDL_VIDEODRIVER'] = 'x11'; // SDL2
      env['SDL_VIDEO_DRIVER'] = 'x11'; // SDL3
    }
    if (!windows) {
      final path = env['PATH'] ?? '/usr/bin:/bin:/usr/sbin:/sbin';
      final extra = ['/opt/homebrew/bin', '/usr/local/bin'].where((d) => !path.contains(d));
      env['PATH'] = [...extra, path].join(':');
    }
    return env;
  }
}
