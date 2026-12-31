// Port of Helpers/ThemeColor.swift + ThemeRoles.swift (terminal mapping) + the bundled Ghostty
// theme list (assets/themes/terminal-themes.json, 819 themes, MIT).

import 'dart:convert';
import 'dart:math' as math;

import 'package:flutter/painting.dart';
import 'package:flutter/services.dart' show rootBundle;

import 'palette.dart';

/// sRGB colour in 0...1 (ThemeRGB).
class Rgb {
  Rgb(double r, double g, double b)
      : r = _c(r),
        g = _c(g),
        b = _c(b);

  factory Rgb.of24(int v) => Rgb(((v >> 16) & 0xFF) / 255, ((v >> 8) & 0xFF) / 255, (v & 0xFF) / 255);

  static Rgb? hex(String s) {
    var t = s.trim().replaceAll('"', '').replaceAll("'", '');
    if (t.startsWith('#')) t = t.substring(1);
    if (t.toLowerCase().startsWith('0x')) t = t.substring(2);
    if (t.length == 3) t = t.split('').map((c) => '$c$c').join();
    if (t.length == 8) t = t.substring(0, 6);
    final v = t.length == 6 ? int.tryParse(t, radix: 16) : null;
    return v == null ? null : Rgb.of24(v);
  }

  static final black = Rgb(0, 0, 0);
  static final white = Rgb(1, 1, 1);

  final double r, g, b;

  static double _c(double v) => v.isFinite ? v.clamp(0.0, 1.0) : 0;

  double get luminance {
    double lin(double c) => c <= 0.04045 ? c / 12.92 : math.pow((c + 0.055) / 1.055, 2.4).toDouble();
    return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
  }

  bool get isDark => luminance < 0.18;

  double contrast(Rgb o) {
    final a = luminance + 0.05, c = o.luminance + 0.05;
    return math.max(a, c) / math.min(a, c);
  }

  Rgb mix(Rgb o, double amount) {
    final t = _c(amount);
    return Rgb(r + (o.r - r) * t, g + (o.g - g) * t, b + (o.b - b) * t);
  }

  double get saturation {
    final mx = math.max(r, math.max(g, b)), mn = math.min(r, math.min(g, b));
    return mx > 0 ? (mx - mn) / mx : 0;
  }

  Rgb best(List<Rgb> candidates) {
    if (candidates.isEmpty) return isDark ? white : black;
    return candidates.reduce((a, c) => contrast(a) >= contrast(c) ? a : c);
  }

  /// Binary-searches 16 steps toward white (dark bg) / black (light bg) until `ratio` is met.
  Rgb ensure(double ratio, Rgb bg) {
    if (contrast(bg) >= ratio) return this;
    final target = bg.isDark ? white : black;
    var lo = 0.0, hi = 1.0;
    for (var i = 0; i < 16; i++) {
      final mid = (lo + hi) / 2;
      if (mix(target, mid).contrast(bg) >= ratio) {
        hi = mid;
      } else {
        lo = mid;
      }
    }
    return mix(target, hi);
  }

  Color get color => Color.fromARGB(255, (r * 255).round(), (g * 255).round(), (b * 255).round());
}

class TerminalTheme {
  TerminalTheme(this.name, this.background, this.foreground, List<Rgb> ansi) : ansi = _filled(ansi, background, foreground);

  /// From 16 optional slots (TerminalTheme.filledAnsi).
  TerminalTheme.partial(this.name, this.background, this.foreground, List<Rgb?> slots) : ansi = _filledSlots(slots, background, foreground);

  final String name;
  final Rgb background;
  final Rgb foreground;
  final List<Rgb> ansi;

  bool get isDark => background.isDark;

  static List<Rgb> _filled(List<Rgb> partial, Rgb bg, Rgb fg) => _filledSlots(partial.take(16).toList(), bg, fg);

  static List<Rgb> _filledSlots(List<Rgb?> partial, Rgb bg, Rgb fg) {
    const defaults = [0x000000, 0xCD3131, 0x0DBC79, 0xE5E510, 0x2472C8, 0xBC3FBC, 0x11A8CD, 0xE5E5E5];
    final out = <Rgb>[];
    for (var i = 0; i < 16; i++) {
      final c = i < partial.length ? partial[i] : null;
      if (c != null) {
        out.add(c);
      } else if (i >= 8) {
        out.add(out[i - 8]);
      } else if (i == 0) {
        out.add(bg.mix(Rgb.black, 0.2));
      } else if (i == 7) {
        out.add(fg);
      } else {
        out.add(Rgb.of24(defaults[i]));
      }
    }
    return out;
  }
}

enum ThemeAccent {
  auto(null),
  red(1),
  green(2),
  yellow(3),
  blue(4),
  magenta(5),
  cyan(6);

  const ThemeAccent(this.ansiIndex);
  final int? ansiIndex;

  String get displayName => this == auto ? 'Auto' : name[0].toUpperCase() + name.substring(1);

  static ThemeAccent byId(String? id) => values.firstWhere((v) => v.name == id, orElse: () => ThemeAccent.auto);
}

Rgb _accentColor(TerminalTheme t, int i) {
  final n = t.ansi[i], br = t.ansi[i + 8];
  return n.contrast(t.background) >= br.contrast(t.background) ? n : br;
}

Rgb resolvedAccent(TerminalTheme t, ThemeAccent choice) {
  if (choice.ansiIndex != null) return _accentColor(t, choice.ansiIndex!);
  final blue = _accentColor(t, 4);
  if (blue.saturation >= 0.18 && blue.contrast(t.background) >= 2.2) return blue;
  final candidates = [4, 5, 6, 2, 3, 1].map((i) => _accentColor(t, i)).toList();
  final readable = candidates.where((c) => c.contrast(t.background) >= 2.2).toList();
  final pool = readable.isEmpty ? candidates : readable;
  return pool.reduce((a, c) => a.saturation >= c.saturation ? a : c);
}

Rgb _readableOn(Rgb fill, List<Rgb> preferred) {
  for (final p in preferred) {
    if (p.contrast(fill) >= 4.5) return p;
  }
  return fill.best([...preferred, Rgb.black, Rgb.white]);
}

/// ThemeRoleMapper.roles(for:accent:) as a PixelPalette.
PixelPalette terminalPalette(TerminalTheme t, ThemeAccent choice) {
  final bg = t.background, fg = t.foreground, dark = t.isDark;
  final accent = resolvedAccent(t, choice);
  final primary = (dark ? accent.mix(Rgb.white, 0.3) : accent.mix(Rgb.black, 0.25)).ensure(3.0, bg);
  final red = t.ansi[1].contrast(bg) >= t.ansi[9].contrast(bg) ? t.ansi[1] : t.ansi[9];
  final errorContainer = bg.mix(red, dark ? 0.32 : 0.22);
  final secondary = bg.mix(accent, 0.22);
  return PixelPalette(
    isDark: dark,
    seedHex: hexOf(accent.color),
    surface: bg.color,
    surfaceContainerLowest: (dark ? bg.mix(Rgb.black, 0.3) : bg.mix(Rgb.white, 0.6)).color,
    surfaceContainerLow: bg.mix(fg, 0.035).color,
    surfaceContainer: bg.mix(fg, 0.06).color,
    surfaceContainerHigh: bg.mix(fg, 0.09).color,
    surfaceContainerHighest: bg.mix(fg, 0.13).color,
    primary: primary.color,
    onPrimary: primary.best([bg, Rgb.black, Rgb.white]).color,
    primaryContainer: accent.color,
    onPrimaryContainer: _readableOn(accent, [bg, bg.mix(Rgb.black, 0.5), fg]).color,
    secondaryContainer: secondary.color,
    onSecondaryContainer: fg.ensure(4.5, secondary).color,
    onSurface: fg.ensure(4.5, bg).color,
    onSurfaceVariant: fg.mix(bg, 0.25).ensure(3.5, bg).color,
    outline: fg.mix(bg, 0.5).color,
    outlineVariant: fg.mix(bg, 0.78).color,
    error: red.ensure(3.0, bg).color,
    errorContainer: errorContainer.color,
    onErrorContainer: (dark ? red.mix(Rgb.white, 0.55) : red.mix(Rgb.black, 0.55)).ensure(4.5, errorContainer).color,
  );
}

/// The bundled themes, loaded once.
class BundledThemes {
  static List<TerminalTheme>? _cache;

  static List<TerminalTheme>? get cached => _cache;

  static Future<List<TerminalTheme>> load() async {
    final c = _cache;
    if (c != null) return c;
    final raw = jsonDecode(await rootBundle.loadString('assets/themes/terminal-themes.json')) as Map<String, dynamic>;
    final out = <TerminalTheme>[];
    for (final t in (raw['themes'] as List).cast<Map<String, dynamic>>()) {
      final bg = Rgb.hex(t['bg'] as String), fg = Rgb.hex(t['fg'] as String);
      if (bg == null || fg == null) continue;
      final ansi = [for (final h in (t['p'] as List? ?? const []).cast<String>()) ?Rgb.hex(h)];
      out.add(TerminalTheme(t['n'] as String, bg, fg, ansi));
    }
    return _cache = out;
  }

  static TerminalTheme? byName(String name) {
    for (final t in _cache ?? const <TerminalTheme>[]) {
      if (t.name == name) return t;
    }
    return null;
  }
}
