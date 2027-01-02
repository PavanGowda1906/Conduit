// Port of Helpers/TerminalTheme.swift's TerminalThemeParser: Ghostty, kitty, Alacritty TOML/YAML,
// pywal colors.json, base16/base24 YAML, Xresources, iTerm2 .itermcolors and Windows Terminal JSON.

import 'dart:convert';

import 'terminal_themes.dart';

enum TerminalThemeFormat {
  ghostty('Ghostty'),
  kitty('kitty'),
  alacritty('Alacritty'),
  pywal('pywal'),
  base16('base16'),
  xresources('Xresources'),
  iterm('iTerm2'),
  windowsTerminal('Windows Terminal'),
  generic('Key/value');

  const TerminalThemeFormat(this.label);
  final String label;
}

class ThemeParseException implements Exception {
  ThemeParseException(this.message);
  final String message;

  static ThemeParseException empty() => ThemeParseException('The file is empty.');
  static ThemeParseException tooLarge() => ThemeParseException('The file is too large to be a color theme.');
  static ThemeParseException missing(String detail) => ThemeParseException('No usable colors found ($detail).');

  @override
  String toString() => message;
}

class ParsedTheme {
  ParsedTheme(this.theme, this.format);
  final TerminalTheme theme;
  final TerminalThemeFormat format;
}

/// Extended hex parser (ThemeRGB(hex:)): `#rgb`, `#rrggbb`, `#rrggbbaa`, `0x…`, `rgb:r/g/b`.
Rgb? parseColor(String text) {
  var s = text.trim();
  s = s.replaceAll(RegExp('''^["']+|["']+\$'''), '');
  final lower = s.toLowerCase();
  if (lower.startsWith('rgb:')) {
    final parts = lower.substring(4).split('/');
    if (parts.length != 3) return null;
    final comps = <double>[];
    for (final p in parts) {
      if (p.isEmpty || p.length > 4) return null;
      final v = int.tryParse(p, radix: 16);
      if (v == null) return null;
      comps.add(v / ((1 << (4 * p.length)) - 1));
    }
    return Rgb(comps[0], comps[1], comps[2]);
  }
  if (lower.startsWith('#')) {
    s = s.substring(1);
  } else if (lower.startsWith('0x')) {
    s = s.substring(2);
  }
  if (s.length == 3) s = s.split('').map((c) => '$c$c').join();
  if (s.length == 8) s = s.substring(0, 6);
  if (s.length != 6 || !RegExp(r'^[0-9a-fA-F]{6}$').hasMatch(s)) return null;
  return Rgb.of24(int.parse(s, radix: 16));
}

class TerminalThemeParser {
  static const maxBytes = 512 * 1024;

  static ParsedTheme parse(List<int> data, String fallbackName) {
    if (data.isEmpty) throw ThemeParseException.empty();
    if (data.length > maxBytes) throw ThemeParseException.tooLarge();
    final text = utf8.decode(data, allowMalformed: true);
    final trimmed = text.trim();
    if (trimmed.isEmpty) throw ThemeParseException.empty();
    if (trimmed.startsWith('<?xml') || trimmed.startsWith('<plist') || trimmed.startsWith('<!DOCTYPE plist')) {
      return _parseITerm(trimmed, fallbackName);
    }
    if (trimmed.startsWith('{')) {
      Object? json;
      try {
        json = jsonDecode(trimmed);
      } catch (_) {
        json = null;
      }
      if (json is Map<String, dynamic>) return _parseJson(json, fallbackName);
    }
    return _parseLines(text, fallbackName);
  }

  static Rgb? _c(Object? v) => v is String ? parseColor(v) : null;

  static ParsedTheme _parseJson(Map<String, dynamic> json, String fallbackName) {
    final colors = json['colors'];
    if (colors is Map) {
      final special = json['special'] is Map ? json['special'] as Map : const {};
      final ansi = [for (var i = 0; i < 16; i++) ?_c(colors['color$i'])];
      final bg = _c(special['background']) ?? (ansi.isNotEmpty ? ansi.first : null);
      final fg = _c(special['foreground']) ?? (ansi.length > 7 ? ansi[7] : null);
      if (bg == null || fg == null) throw ThemeParseException.missing('pywal JSON without background/foreground');
      return ParsedTheme(TerminalTheme(fallbackName, bg, fg, ansi), TerminalThemeFormat.pywal);
    }
    var scheme = json;
    final schemes = json['schemes'];
    if (schemes is List && schemes.isNotEmpty && schemes.first is Map<String, dynamic>) scheme = schemes.first as Map<String, dynamic>;
    const names = ['black', 'red', 'green', 'yellow', 'blue', 'purple', 'cyan', 'white'];
    final normal = [for (final n in names) ?_c(scheme[n])];
    final bright = [for (final n in names) ?_c(scheme['bright${n[0].toUpperCase()}${n.substring(1)}'])];
    final bg = _c(scheme['background']), fg = _c(scheme['foreground']);
    if (bg == null || fg == null) throw ThemeParseException.missing('JSON without background/foreground');
    final name = scheme['name'] is String && (scheme['name'] as String).isNotEmpty ? scheme['name'] as String : fallbackName;
    final ansi = normal.length == 8 ? [...normal, if (bright.length == 8) ...bright] : <Rgb>[];
    return ParsedTheme(TerminalTheme(name, bg, fg, ansi), TerminalThemeFormat.windowsTerminal);
  }

  /// Minimal XML plist reader for iTerm2's `<key>Name</key><dict>…Component…</dict>` layout.
  static ParsedTheme _parseITerm(String xml, String fallbackName) {
    final colors = <String, Rgb>{};
    final entry = RegExp(r'<key>\s*([^<]+?)\s*</key>\s*<dict>(.*?)</dict>', dotAll: true);
    final comp = RegExp(r'<key>\s*(Red|Green|Blue) Component\s*</key>\s*<(?:real|integer)>\s*([-0-9.eE+]+)\s*</(?:real|integer)>');
    for (final m in entry.allMatches(xml)) {
      final parts = <String, double>{};
      for (final c in comp.allMatches(m.group(2)!)) {
        final v = double.tryParse(c.group(2)!);
        if (v != null) parts[c.group(1)!] = v;
      }
      if (parts.length == 3) colors[m.group(1)!] = Rgb(parts['Red']!, parts['Green']!, parts['Blue']!);
    }
    if (colors.isEmpty && !xml.contains('<dict>')) throw ThemeParseException.missing('unreadable property list');
    final ansi = [for (var i = 0; i < 16; i++) ?colors['Ansi $i Color']];
    final bg = colors['Background Color'], fg = colors['Foreground Color'];
    if (bg == null || fg == null) throw ThemeParseException.missing('iTerm2 colors without background/foreground');
    return ParsedTheme(TerminalTheme(fallbackName, bg, fg, ansi.length == 16 ? ansi : const []), TerminalThemeFormat.iterm);
  }

  static const _ansiNames = ['black', 'red', 'green', 'yellow', 'blue', 'magenta', 'cyan', 'white'];

  static ParsedTheme _parseLines(String text, String fallbackName) {
    Rgb? bg, fg;
    final ansi = List<Rgb?>.filled(16, null);
    final base16 = <int, Rgb>{};
    String? name;
    var tomlSection = '';
    final yamlStack = <(int, String)>[];
    TerminalThemeFormat? format;
    final macros = <String, String>{};
    void note(TerminalThemeFormat f) => format ??= f;

    for (final rawLine in const LineSplitter().convert(text)) {
      var indent = 0;
      while (indent < rawLine.length && (rawLine[indent] == ' ' || rawLine[indent] == '\t')) {
        indent++;
      }
      var line = rawLine.trim();
      if (line.startsWith('#define')) {
        final parts = line.split(RegExp(r'[ \t]+'));
        if (parts.length >= 3) macros[parts[1]] = parts[2];
        continue;
      }
      if (line.isEmpty || line.startsWith('#') || line.startsWith('!') || line.startsWith(';') || line.startsWith('//')) continue;
      if (line.startsWith('[') && line.endsWith(']')) {
        tomlSection = line.substring(1, line.length - 1).trim().toLowerCase();
        yamlStack.clear();
        note(TerminalThemeFormat.alacritty);
        continue;
      }
      if (line.startsWith('- ')) line = line.substring(2);
      final kv = _splitKeyValue(line);
      if (kv == null) continue;
      var key = kv.$1.replaceAll(RegExp('''^["' ]+|["' ]+\$'''), '').toLowerCase();
      var value = _stripInlineComment(kv.$2).trim();
      final sep = kv.$3;
      value = macros[value] ?? value;
      if (sep == ':') {
        while (yamlStack.isNotEmpty && yamlStack.last.$1 >= indent) {
          yamlStack.removeLast();
        }
        if (value.isEmpty) {
          yamlStack.add((indent, key));
          continue;
        }
      }
      var keyPrefix = '';
      final cut = key.lastIndexOf(RegExp(r'[*.]'));
      if (cut >= 0) {
        final tail = key.substring(cut + 1);
        if (tail.isNotEmpty) {
          if (key.contains('*') || sep == ':') note(TerminalThemeFormat.xresources);
          keyPrefix = key.substring(0, cut).replaceAll('*', '.').replaceAll(RegExp(r'^\.+|\.+$'), '');
          key = tail;
        }
      }
      final section = [tomlSection, ...yamlStack.map((e) => e.$2), keyPrefix].where((e) => e.isNotEmpty).join('.');
      if (key == 'name' || key == 'scheme' || key == 'scheme-name') {
        final v = value.replaceAll(RegExp('''^["']+|["']+\$'''), '');
        if (v.isNotEmpty && parseColor(v) == null) name = v;
        continue;
      }
      if (key == 'palette' && value.contains('=')) {
        final eq = value.indexOf('=');
        final i = int.tryParse(value.substring(0, eq).trim());
        final c = parseColor(value.substring(eq + 1));
        if (i != null && i >= 0 && i < 16 && c != null) {
          ansi[i] = c;
          note(TerminalThemeFormat.ghostty);
        }
        continue;
      }
      final color = parseColor(_firstToken(value));
      if (color == null) continue;
      if (key.length == 6 && key.startsWith('base')) {
        final i = int.tryParse(key.substring(4), radix: 16);
        if (i != null) {
          base16[i] = color;
          note(TerminalThemeFormat.base16);
          continue;
        }
      }
      if (key.startsWith('color')) {
        final i = int.tryParse(key.substring(5));
        if (i != null && i >= 0 && i < 16) {
          ansi[i] = color;
          note(sep == ' ' ? TerminalThemeFormat.kitty : TerminalThemeFormat.generic);
          continue;
        }
      }
      final ai = _ansiNames.indexOf(key);
      if (ai >= 0) {
        if (section.endsWith('bright')) {
          ansi[8 + ai] = color;
          note(TerminalThemeFormat.alacritty);
        } else if (section.endsWith('normal')) {
          ansi[ai] = color;
          note(TerminalThemeFormat.alacritty);
        }
        continue;
      }
      switch (key) {
        case 'background':
          if (!section.endsWith('selection') && !section.endsWith('cursor')) bg = color;
        case 'foreground':
          if (!section.endsWith('selection') && !section.endsWith('cursor')) fg = color;
      }
    }
    if (base16.isNotEmpty) {
      bg ??= base16[0x00];
      fg ??= base16[0x05];
      const map = {0: 0x00, 1: 0x08, 2: 0x0B, 3: 0x0A, 4: 0x0D, 5: 0x0E, 6: 0x0C, 7: 0x05, 8: 0x03, 9: 0x08, 10: 0x0B, 11: 0x0A, 12: 0x0D, 13: 0x0E, 14: 0x0C, 15: 0x07};
      map.forEach((slot, base) {
        if (ansi[slot] == null) ansi[slot] = base16[base];
      });
      const bright = {9: 0x12, 10: 0x14, 11: 0x13, 12: 0x16, 13: 0x17, 14: 0x15};
      bright.forEach((slot, base) {
        final c = base16[base];
        if (c != null) ansi[slot] = c;
      });
    }
    bg ??= ansi[0];
    fg ??= ansi[7];
    if (bg == null || fg == null) throw ThemeParseException.missing('expected background and foreground');
    return ParsedTheme(TerminalTheme.partial(name ?? fallbackName, bg, fg, ansi), format ?? TerminalThemeFormat.generic);
  }

  static (String, String, String)? _splitKeyValue(String line) {
    final eq = line.indexOf('=');
    final colon = line.indexOf(':');
    final space = line.indexOf(RegExp(r'[ \t]'));
    final cands = <(int, String)>[if (eq >= 0) (eq, '='), if (colon >= 0) (colon, ':')];
    (int, String)? pick;
    if (cands.isNotEmpty) {
      pick = cands.reduce((a, b) => a.$1 <= b.$1 ? a : b);
    } else if (space >= 0) {
      pick = (space, ' ');
    }
    if (pick == null) return null;
    if (space >= 0 && space < pick.$1) {
      final before = line.substring(0, space);
      final rest = line.substring(space).trim();
      if (rest.startsWith('=') || rest.startsWith(':')) return (before, rest.substring(1), rest[0]);
      return (before, rest, ' ');
    }
    return (line.substring(0, pick.$1), line.substring(pick.$1 + 1), pick.$2);
  }

  static String _stripInlineComment(String value) {
    final v = value.trim();
    if (v.isEmpty || (v[0] != '"' && v[0] != "'")) {
      for (final marker in [' #', '\t#']) {
        final i = v.indexOf(marker);
        if (i >= 0) return v.substring(0, i);
      }
      return v;
    }
    final body = v.substring(1);
    final end = body.indexOf(v[0]);
    return end >= 0 ? body.substring(0, end) : v;
  }

  static String _firstToken(String value) {
    final v = value.replaceAll(RegExp('''^["' ]+|["' ]+\$'''), '');
    final parts = v.split(RegExp(r'[ \t,]')).where((e) => e.isNotEmpty);
    return parts.isEmpty ? v : parts.first;
  }
}
