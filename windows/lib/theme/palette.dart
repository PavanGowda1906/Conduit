// Port of ../macos/Conduit/UI/PixelTheme/PixelPalette.swift.
// Same roles, presets, hard-coded Pixel Blue dark table and HSB derive() maths, so both apps
// produce the same colours from the same theme choice.

import 'package:flutter/painting.dart';

/// Five curated Material You / PixelOS Monet seed presets.
enum MonetSeedPreset {
  pixelBlue('pixel_blue', 'Pixel Blue', '#A8C7FA', 217 / 360, 0.33,
      [0xFFA8C7FA, 0xFFD3E2FF, 0xFF274773, 0xFF0A315B]),
  sage('sage', 'Sage', '#9CD699', 117 / 360, 0.28, [0xFF9CD699, 0xFFC2ECC0, 0xFF244F27, 0xFF123815]),
  terracotta('terracotta', 'Terracotta', '#E5A982', 23 / 360, 0.43,
      [0xFFE5A982, 0xFFFFDCC6, 0xFF6B3B1E, 0xFF46220B]),
  lavender('lavender', 'Lavender', '#D1BCF5', 262 / 360, 0.24, [0xFFD1BCF5, 0xFFECE0FD, 0xFF49346D, 0xFF331F54]),
  monochrome('monochrome', 'Monochrome', '#C7C6CB', 220 / 360, 0.02,
      [0xFFC7C6CB, 0xFFE4E2E7, 0xFF44464C, 0xFF2D3036]);

  const MonetSeedPreset(this.id, this.displayName, this.seedHex, this.hue, this.saturation, this.swatch);

  final String id;
  final String displayName;
  final String seedHex;
  final double hue;
  final double saturation;

  /// Four-quadrant preview swatch (PixelOS Wallpaper & Style circles).
  final List<int> swatch;

  static MonetSeedPreset? byId(String id) {
    for (final p in values) {
      if (p.id == id) return p;
    }
    return null;
  }
}

enum AppearancePreference {
  light('light', 'Light'),
  dark('dark', 'Dark'),
  system('system', 'System');

  const AppearancePreference(this.id, this.displayName);
  final String id;
  final String displayName;

  static AppearancePreference byId(String? id) =>
      values.firstWhere((v) => v.id == id, orElse: () => AppearancePreference.dark);
}

/// `NSColor(hue:saturation:brightness:)` (HSB/HSV, all 0...1) in sRGB.
Color hsb(double h, double s, double b) {
  h = h % 1.0;
  if (h < 0) h += 1.0;
  s = s.clamp(0.0, 1.0);
  b = b.clamp(0.0, 1.0);
  final i = (h * 6).floor();
  final f = h * 6 - i;
  final p = b * (1 - s);
  final q = b * (1 - f * s);
  final t = b * (1 - (1 - f) * s);
  final (r, g, bl) = switch (i % 6) {
    0 => (b, t, p),
    1 => (q, b, p),
    2 => (p, b, t),
    3 => (p, q, b),
    4 => (t, p, b),
    _ => (b, p, q),
  };
  return Color.fromARGB(255, (r * 255).round(), (g * 255).round(), (bl * 255).round());
}

String hexOf(Color c) {
  String two(double v) => (v * 255).round().toRadixString(16).padLeft(2, '0').toUpperCase();
  return '#${two(c.r)}${two(c.g)}${two(c.b)}';
}

/// The 19-role PixelOS palette every widget reads.
class PixelPalette {
  const PixelPalette({
    required this.isDark,
    required this.seedHex,
    required this.surface,
    required this.surfaceContainerLowest,
    required this.surfaceContainerLow,
    required this.surfaceContainer,
    required this.surfaceContainerHigh,
    required this.surfaceContainerHighest,
    required this.primary,
    required this.onPrimary,
    required this.primaryContainer,
    required this.onPrimaryContainer,
    required this.secondaryContainer,
    required this.onSecondaryContainer,
    required this.onSurface,
    required this.onSurfaceVariant,
    required this.outline,
    required this.outlineVariant,
    required this.error,
    required this.errorContainer,
    required this.onErrorContainer,
  });

  final bool isDark;
  final String seedHex;
  final Color surface;
  final Color surfaceContainerLowest;
  final Color surfaceContainerLow;
  final Color surfaceContainer;
  final Color surfaceContainerHigh;
  final Color surfaceContainerHighest;
  final Color primary;
  final Color onPrimary;
  final Color primaryContainer;
  final Color onPrimaryContainer;
  final Color secondaryContainer;
  final Color onSecondaryContainer;
  final Color onSurface;
  final Color onSurfaceVariant;
  final Color outline;
  final Color outlineVariant;
  final Color error;
  final Color errorContainer;
  final Color onErrorContainer;

  static final PixelPalette pixelBlueDark = forPreset(MonetSeedPreset.pixelBlue, isDark: true);
  static final PixelPalette pixelBlueLight = forPreset(MonetSeedPreset.pixelBlue, isDark: false);

  static PixelPalette forPreset(MonetSeedPreset preset, {required bool isDark}) {
    if (preset == MonetSeedPreset.pixelBlue && isDark) {
      return const PixelPalette(
        isDark: true,
        seedHex: '#A8C7FA',
        surface: Color(0xFF111318),
        surfaceContainerLowest: Color(0xFF0C0E13),
        surfaceContainerLow: Color(0xFF191C20),
        surfaceContainer: Color(0xFF1E2025),
        surfaceContainerHigh: Color(0xFF23262C),
        surfaceContainerHighest: Color(0xFF2D3037),
        primary: Color(0xFFD3E2FF),
        onPrimary: Color(0xFF0A315B),
        primaryContainer: Color(0xFFA8C7FA),
        onPrimaryContainer: Color(0xFF062E6F),
        secondaryContainer: Color(0xFF464951),
        onSecondaryContainer: Color(0xFFD8DAE3),
        onSurface: Color(0xFFE2E2E9),
        onSurfaceVariant: Color(0xFFC3C6D0),
        outline: Color(0xFF8D9199),
        outlineVariant: Color(0xFF43474F),
        error: Color(0xFFFFB4AB),
        errorContainer: Color(0xFF93000A),
        onErrorContainer: Color(0xFFFFDAD6),
      );
    }
    return derive(hue: preset.hue, saturation: preset.saturation, seedHex: preset.seedHex, isDark: isDark);
  }

  /// Single-seed tonal derivation (PixelPalette.swift `derive`).
  static PixelPalette derive({required double hue, required double saturation, String? seedHex, required bool isDark}) {
    var h = hue % 1.0;
    if (h < 0) h += 1.0;
    final s = saturation.clamp(0.0, 0.55);
    final n = (s * 0.28) < 0.14 ? s * 0.28 : 0.14;
    double minD(double a, double b) => a < b ? a : b;
    double maxD(double a, double b) => a > b ? a : b;
    if (isDark) {
      final primaryContainer = hsb(h, s, 0.96);
      return PixelPalette(
        isDark: true,
        seedHex: seedHex ?? hexOf(primaryContainer),
        surface: hsb(h, n * 1.1, 0.095),
        surfaceContainerLowest: hsb(h, n * 1.2, 0.072),
        surfaceContainerLow: hsb(h, n * 1.0, 0.125),
        surfaceContainer: hsb(h, n * 0.95, 0.145),
        surfaceContainerHigh: hsb(h, n * 0.9, 0.172),
        surfaceContainerHighest: hsb(h, n * 0.85, 0.215),
        primary: hsb(h, maxD(s * 0.55, 0.02), 0.99),
        onPrimary: hsb(h, minD(s * 1.8, 0.88), 0.28),
        primaryContainer: primaryContainer,
        onPrimaryContainer: hsb(h, minD(s * 1.9, 0.92), 0.32),
        secondaryContainer: hsb(h, n * 0.8, 0.30),
        onSecondaryContainer: hsb(h, n * 0.4, 0.86),
        onSurface: hsb(h, n * 0.35, 0.91),
        onSurfaceVariant: hsb(h, n * 0.45, 0.78),
        outline: hsb(h, n * 0.4, 0.58),
        outlineVariant: hsb(h, n * 0.6, 0.31),
        error: const Color(0xFFFFB4AB),
        errorContainer: const Color(0xFF93000A),
        onErrorContainer: const Color(0xFFFFDAD6),
      );
    }
    final ls = minD(s * 0.85, 0.48);
    final primaryContainer = hsb(h, maxD(ls * 0.52, 0.02), 0.96);
    return PixelPalette(
      isDark: false,
      seedHex: seedHex ?? hexOf(primaryContainer),
      surface: hsb(h, n * 0.35, 0.975),
      surfaceContainerLowest: const Color(0xFFFFFFFF),
      surfaceContainerLow: hsb(h, n * 0.42, 0.945),
      surfaceContainer: hsb(h, n * 0.48, 0.922),
      surfaceContainerHigh: hsb(h, n * 0.54, 0.896),
      surfaceContainerHighest: hsb(h, n * 0.58, 0.865),
      primary: hsb(h, minD(ls * 1.65, 0.78), 0.58),
      onPrimary: const Color(0xFFFFFFFF),
      primaryContainer: primaryContainer,
      onPrimaryContainer: hsb(h, minD(ls * 1.85, 0.90), 0.24),
      secondaryContainer: hsb(h, n * 0.65, 0.84),
      onSecondaryContainer: hsb(h, n * 0.7, 0.19),
      onSurface: hsb(h, n * 0.6, 0.13),
      onSurfaceVariant: hsb(h, n * 0.55, 0.32),
      outline: hsb(h, n * 0.4, 0.49),
      outlineVariant: hsb(h, n * 0.45, 0.78),
      error: const Color(0xFFBA1A1A),
      errorContainer: const Color(0xFFFFDAD6),
      onErrorContainer: const Color(0xFF410002),
    );
  }

  /// Linear interpolation of every role (palette cross-fades).
  static PixelPalette lerp(PixelPalette a, PixelPalette b, double t) {
    Color l(Color x, Color y) => Color.lerp(x, y, t)!;
    return PixelPalette(
      isDark: t < 0.5 ? a.isDark : b.isDark,
      seedHex: t < 0.5 ? a.seedHex : b.seedHex,
      surface: l(a.surface, b.surface),
      surfaceContainerLowest: l(a.surfaceContainerLowest, b.surfaceContainerLowest),
      surfaceContainerLow: l(a.surfaceContainerLow, b.surfaceContainerLow),
      surfaceContainer: l(a.surfaceContainer, b.surfaceContainer),
      surfaceContainerHigh: l(a.surfaceContainerHigh, b.surfaceContainerHigh),
      surfaceContainerHighest: l(a.surfaceContainerHighest, b.surfaceContainerHighest),
      primary: l(a.primary, b.primary),
      onPrimary: l(a.onPrimary, b.onPrimary),
      primaryContainer: l(a.primaryContainer, b.primaryContainer),
      onPrimaryContainer: l(a.onPrimaryContainer, b.onPrimaryContainer),
      secondaryContainer: l(a.secondaryContainer, b.secondaryContainer),
      onSecondaryContainer: l(a.onSecondaryContainer, b.onSecondaryContainer),
      onSurface: l(a.onSurface, b.onSurface),
      onSurfaceVariant: l(a.onSurfaceVariant, b.onSurfaceVariant),
      outline: l(a.outline, b.outline),
      outlineVariant: l(a.outlineVariant, b.outlineVariant),
      error: l(a.error, b.error),
      errorContainer: l(a.errorContainer, b.errorContainer),
      onErrorContainer: l(a.onErrorContainer, b.onErrorContainer),
    );
  }

  @override
  bool operator ==(Object other) =>
      other is PixelPalette &&
      other.isDark == isDark &&
      other.surface == surface &&
      other.primaryContainer == primaryContainer &&
      other.onSurface == onSurface &&
      other.surfaceContainerHigh == surfaceContainerHigh;

  @override
  int get hashCode => Object.hash(isDark, surface, primaryContainer, onSurface, surfaceContainerHigh);
}
