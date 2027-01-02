// Port of UserThemeLibrary (ThemeLibrary.swift): theme files in ~/.config/conduit/themes and
// ~/.config/ghostty/themes plus the live pywal cache, re-read when they change.

import 'dart:async';
import 'dart:io';

import 'package:flutter/foundation.dart';

import '../theme/terminal_themes.dart';
import '../theme/theme_parser.dart';
import 'windows_safety.dart';

class UserThemeEntry {
  UserThemeEntry({required this.id, required this.fileName, this.theme, this.format, this.error, required this.isLive, required this.sourceLabel});
  final String id;
  final String fileName;
  final TerminalTheme? theme;
  final TerminalThemeFormat? format;
  final String? error;
  final bool isLive;
  final String sourceLabel;
  String get displayName => theme?.name ?? fileName;

  String get _sig => '$id|${theme?.name}|${theme == null ? '' : hexSig(theme!)}|$error';
  static String hexSig(TerminalTheme t) => [t.background, t.foreground, ...t.ansi].map((c) => c.color.toARGB32()).join(',');
}

String get _home => (Platform.isWindows ? Platform.environment['USERPROFILE'] : Platform.environment['HOME']) ?? '';
String _join(List<String> parts) => parts.join(Platform.pathSeparator);

class UserThemeLibrary extends ChangeNotifier {
  UserThemeLibrary._() {
    entries = _scan();
    _rewatch();
  }

  static final UserThemeLibrary instance = UserThemeLibrary._();

  static String get themesFolder => _join([_home, '.config', 'conduit', 'themes']);
  static String get ghosttyThemesFolder => _join([_home, '.config', 'ghostty', 'themes']);
  static String get pywalFile => _join([_home, '.cache', 'wal', 'colors.json']);

  /// `~\…` for display.
  static String tilde(String path) => _home.isNotEmpty && path.startsWith(_home) ? '~${path.substring(_home.length)}' : path;

  List<UserThemeEntry> entries = [];
  final List<StreamSubscription<FileSystemEvent>> _watchers = [];
  Timer? _pending;

  UserThemeEntry? entry(String id) {
    for (final e in entries) {
      if (e.id == id) return e;
    }
    return null;
  }

  void rescan() {
    final found = _scan();
    if (found.map((e) => e._sig).join('\n') != entries.map((e) => e._sig).join('\n')) {
      entries = found;
      notifyListeners();
    }
  }

  /// Validates and copies a theme file into the Conduit themes folder; returns its new path.
  String importTheme(String source) {
    final f = File(source);
    final data = f.readAsBytesSync();
    final base = source.split(RegExp(r'[\\/]')).last;
    final dot = base.lastIndexOf('.');
    TerminalThemeParser.parse(data, dot > 0 ? base.substring(0, dot) : base);
    final dir = Directory(themesFolder)..createSync(recursive: true);
    final dest = _unique(dir.path, base);
    File(dest).writeAsBytesSync(data, flush: true);
    _rewatch();
    rescan();
    return dest;
  }

  Future<void> revealThemesFolder() async {
    final dir = Directory(themesFolder)..createSync(recursive: true);
    _rewatch();
    if (Platform.isWindows) {
      await Process.run(explorerExe, [dir.path]);
    } else if (Platform.isMacOS) {
      await Process.run('open', [dir.path]);
    }
  }

  void _rewatch() {
    for (final w in _watchers) {
      w.cancel();
    }
    _watchers.clear();
    for (final d in [themesFolder, ghosttyThemesFolder, File(pywalFile).parent.path]) {
      final dir = Directory(d);
      if (!dir.existsSync()) continue;
      try {
        _watchers.add(dir.watch().listen((_) => _schedule(), onError: (_) {}));
      } catch (_) {
        // Watching unsupported here: Reload still works.
      }
    }
  }

  void _schedule() {
    _pending?.cancel();
    _pending = Timer(const Duration(milliseconds: 250), rescan);
  }

  static String _unique(String folder, String fileName) {
    final dot = fileName.lastIndexOf('.');
    final base = dot > 0 ? fileName.substring(0, dot) : fileName;
    final ext = dot > 0 ? fileName.substring(dot + 1) : '';
    var candidate = _join([folder, fileName]);
    var n = 2;
    while (File(candidate).existsSync()) {
      candidate = _join([folder, ext.isEmpty ? '$base $n' : '$base $n.$ext']);
      n++;
    }
    return candidate;
  }

  static List<UserThemeEntry> _scan() {
    final out = <UserThemeEntry>[];
    if (File(pywalFile).existsSync()) out.add(_entry(pywalFile, 'pywal (live)', true, 'pywal'));
    for (final (folder, label) in [(themesFolder, 'Conduit themes folder'), (ghosttyThemesFolder, 'Ghostty themes')]) {
      final dir = Directory(folder);
      if (!dir.existsSync()) continue;
      List<FileSystemEntity> items;
      try {
        items = dir.listSync(followLinks: false);
      } catch (_) {
        continue;
      }
      final files = items.whereType<File>().where((f) => !f.uri.pathSegments.last.startsWith('.')).toList()
        ..sort((a, b) => a.path.toLowerCase().compareTo(b.path.toLowerCase()));
      for (final f in files) {
        out.add(_entry(f.path, label, false, null));
      }
    }
    return out;
  }

  static UserThemeEntry _entry(String path, String label, bool live, String? name) {
    final fileName = path.split(RegExp(r'[\\/]')).last;
    final dot = fileName.lastIndexOf('.');
    final fallback = name ?? (dot > 0 ? fileName.substring(0, dot) : fileName);
    try {
      final f = File(path);
      if (f.lengthSync() > TerminalThemeParser.maxBytes) throw ThemeParseException.tooLarge();
      final parsed = TerminalThemeParser.parse(f.readAsBytesSync(), fallback);
      final t = name == null ? parsed.theme : TerminalTheme(name, parsed.theme.background, parsed.theme.foreground, parsed.theme.ansi);
      return UserThemeEntry(id: path, fileName: fileName, theme: t, format: parsed.format, isLive: live, sourceLabel: label);
    } on ThemeParseException catch (e) {
      return UserThemeEntry(id: path, fileName: fileName, error: e.message, isLive: live, sourceLabel: label);
    } on FileSystemException {
      return UserThemeEntry(id: path, fileName: fileName, error: "Couldn't read this file", isLive: live, sourceLabel: label);
    }
  }
}
