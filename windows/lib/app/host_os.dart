// What differs between the desktop OSes Conduit runs on (Windows, Linux, and macOS development
// builds): the file manager's name, opening and revealing files, and the user's standard folders.
// Every process call uses an argument array, never a shell string.

import 'dart:io';

abstract final class HostOs {
  /// The user's file manager, as named in buttons and help text.
  static String get fileManagerName => fileManagerNameFor(_os);

  static String fileManagerNameFor(String os) => switch (os) {
        'windows' => 'Explorer',
        'macos' => 'Finder',
        _ => 'Files',
      };

  /// "Show in Explorer" / "Reveal in Finder" / "Show in Files".
  static String get revealLabel => revealLabelFor(_os);

  static String revealLabelFor(String os) => os == 'macos' ? 'Reveal in Finder' : 'Show in ${fileManagerNameFor(os)}';

  static String get _os => Platform.operatingSystem;

  /// The home folder (`%USERPROFILE%` on Windows, `$HOME` elsewhere); null when unset.
  static String? get home {
    final h = Platform.isWindows ? Platform.environment['USERPROFILE'] : Platform.environment['HOME'];
    return (h == null || h.isEmpty) ? null : h;
  }

  /// A standard folder: [kind] is an XDG user-dir key (`DOWNLOAD`, `PICTURES`, `VIDEOS`,
  /// `DESKTOP`, `DOCUMENTS`). Linux reads `user-dirs.dirs` (localized folder names); other systems
  /// use [fallbackName] under the home folder.
  static String? userDir(String kind, String fallbackName) {
    final h = home;
    if (h == null) return null;
    if (Platform.isLinux) {
      final configHome = Platform.environment['XDG_CONFIG_HOME'];
      final base = (configHome != null && configHome.startsWith('/')) ? configHome : '$h/.config';
      try {
        final f = File('$base/user-dirs.dirs');
        if (f.existsSync()) {
          final dir = parseUserDirs(f.readAsStringSync(), h)[kind];
          if (dir != null) return dir;
        }
      } on FileSystemException {
        // Fall through to the default name.
      }
    }
    return '$h${Platform.pathSeparator}$fallbackName';
  }

  /// Parses `~/.config/user-dirs.dirs` (`XDG_DOWNLOAD_DIR="$HOME/Downloads"`) into
  /// `{'DOWNLOAD': '/home/me/Downloads'}`. Only `$HOME/...` and absolute paths are accepted; a dir
  /// set to `$HOME` itself means "disabled" and is skipped.
  static Map<String, String> parseUserDirs(String text, String home) {
    final out = <String, String>{};
    final line = RegExp(r'^\s*XDG_([A-Z]+)_DIR\s*=\s*"(.*)"\s*$');
    for (final l in text.split('\n')) {
      final m = line.firstMatch(l);
      if (m == null) continue;
      var v = m.group(2)!.replaceAll(r'\"', '"');
      if (v.startsWith(r'$HOME')) {
        v = home + v.substring(5);
      } else if (!v.startsWith('/')) {
        continue;
      }
      while (v.length > 1 && v.endsWith('/')) {
        v = v.substring(0, v.length - 1);
      }
      if (v == home || v.contains('/../') || v.endsWith('/..')) continue;
      out[m.group(1)!] = v;
    }
    return out;
  }

  /// Opens a file, folder or URL with its default app.
  static Future<void> open(String target) async {
    try {
      if (Platform.isWindows) {
        await Process.run('explorer.exe', [target]);
      } else if (Platform.isMacOS) {
        await Process.run('open', [target]);
      } else {
        await Process.run('xdg-open', [target]);
      }
    } on ProcessException {
      // No opener installed: nothing to do.
    }
  }

  /// Shows [path] selected in the file manager. Linux asks the desktop's file manager over D-Bus
  /// (`org.freedesktop.FileManager1.ShowItems`: Dolphin, Files, Nemo, Thunar...) and falls back to
  /// opening the containing folder.
  static Future<void> reveal(String path) async {
    try {
      if (Platform.isWindows) {
        await Process.run('explorer.exe', ['/select,', path]);
      } else if (Platform.isMacOS) {
        await Process.run('open', ['-R', path]);
      } else {
        final r = await Process.run('gdbus', [
          'call',
          '--session',
          '--dest',
          'org.freedesktop.FileManager1',
          '--object-path',
          '/org/freedesktop/FileManager1',
          '--method',
          'org.freedesktop.FileManager1.ShowItems',
          '[${gvariantString(Uri.file(path).toString())}]',
          "''",
        ]).timeout(const Duration(seconds: 5));
        if (r.exitCode != 0) await open(parentOf(path));
      }
    } on Exception {
      if (Platform.isLinux) await open(parentOf(path));
    }
  }

  /// A GVariant text-format string literal: single-quoted, with `\` and `'` escaped, so a file
  /// name can never change the shape of the D-Bus call.
  static String gvariantString(String s) => "'${s.replaceAll(r'\', r'\\').replaceAll("'", r"\'")}'";

  static String parentOf(String path) {
    final i = path.lastIndexOf(Platform.pathSeparator);
    return i > 0 ? path.substring(0, i) : Platform.pathSeparator;
  }
}
