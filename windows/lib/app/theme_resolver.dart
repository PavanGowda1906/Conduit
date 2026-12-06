// Port of PixelThemeStore resolution (static Monet presets + appearance). Terminal/custom themes
// and dynamic sources are added with the Settings theme studio.

import 'dart:ui' show Brightness, Color, PlatformDispatcher;

import '../theme/palette.dart';
import '../theme/terminal_themes.dart';
import 'settings_store.dart';
import 'theme_store.dart';
import 'user_theme_library.dart';

/// Android 5x13 system palette -> roles (ThemeRoles.swift `roles(for:isDark:)`). Tones are
/// indexed 0, 10, 50, 100 ... 900, 1000.
PixelPalette? phonePalette(List<int> tones, bool isDark) {
  if (tones.length != 65) return null;
  Color t(int palette, int tone) {
    const idx = [0, 10, 50, 100, 200, 300, 400, 500, 600, 700, 800, 900, 1000];
    return Color(0xFF000000 | (tones[palette * 13 + idx.indexOf(tone)] & 0xFFFFFF));
  }
  Color mix(Color a, Color b, double f) => Color.lerp(a, b, f)!;
  const a1 = 0, a2 = 1, n1 = 3, n2 = 4;
  if (isDark) {
    return PixelPalette(
      isDark: true,
      seedHex: hexOf(t(a1, 500)),
      surface: mix(t(n1, 900), t(n1, 1000), .35),
      surfaceContainerLowest: mix(t(n1, 900), t(n1, 1000), .55),
      surfaceContainerLow: t(n1, 900),
      surfaceContainer: mix(t(n1, 900), t(n1, 800), .25),
      surfaceContainerHigh: mix(t(n1, 900), t(n1, 800), .5),
      surfaceContainerHighest: t(n1, 800),
      primary: t(a1, 100),
      onPrimary: t(a1, 800),
      primaryContainer: t(a1, 200),
      onPrimaryContainer: Rgb.of24(t(a1, 800).toARGB32() & 0xFFFFFF).ensure(4.5, Rgb.of24(t(a1, 200).toARGB32() & 0xFFFFFF)).color,
      secondaryContainer: t(a2, 700),
      onSecondaryContainer: t(a2, 100),
      onSurface: t(n1, 100),
      onSurfaceVariant: t(n2, 200),
      outline: t(n2, 400),
      outlineVariant: t(n2, 700),
      error: const Color(0xFFFFB4AB),
      errorContainer: const Color(0xFF93000A),
      onErrorContainer: const Color(0xFFFFDAD6),
    );
  }
  return PixelPalette(
    isDark: false,
    seedHex: hexOf(t(a1, 500)),
    surface: mix(t(n1, 10), t(n1, 50), .5),
    surfaceContainerLowest: t(n1, 0),
    surfaceContainerLow: t(n1, 50),
    surfaceContainer: mix(t(n1, 50), t(n1, 100), .5),
    surfaceContainerHigh: t(n1, 100),
    surfaceContainerHighest: mix(t(n1, 100), t(n1, 200), .4),
    primary: t(a1, 600),
    onPrimary: t(n1, 0),
    primaryContainer: t(a1, 100),
    onPrimaryContainer: t(a1, 900),
    secondaryContainer: t(a2, 100),
    onSecondaryContainer: t(a2, 900),
    onSurface: t(n1, 900),
    onSurfaceVariant: t(n2, 700),
    outline: t(n2, 500),
    outlineVariant: t(n2, 200),
    error: const Color(0xFFBA1A1A),
    errorContainer: const Color(0xFFFFDAD6),
    onErrorContainer: const Color(0xFF410002),
  );
}

PixelPalette resolvePalette(SettingsStore s) {
  final store = ThemeStore.instance;
  if (store != null) return store.palette;
  final appearance = AppearancePreference.byId(s.appearance);
  final isDark = switch (appearance) {
    AppearancePreference.dark => true,
    AppearancePreference.light => false,
    AppearancePreference.system => PlatformDispatcher.instance.platformBrightness == Brightness.dark,
  };
  if (s.dynamicSource == 'phone') {
    final phone = phonePalette(s.lastPhoneTones, isDark);
    if (phone != null) return phone;
  }
  return resolveStaticPalette(s, isDark);
}

/// The selected bundled terminal theme or user theme file, when the static choice is one.
TerminalTheme? selectedTerminalTheme(SettingsStore s) {
  final id = s.staticTheme;
  if (id.startsWith('terminal:')) return BundledThemes.byName(id.substring(9));
  if (id.startsWith('custom:')) return UserThemeLibrary.instance.entry(id.substring(7))?.theme;
  return null;
}

/// The static (fallback) theme: Material You preset, or a terminal theme (own light/dark).
PixelPalette resolveStaticPalette(SettingsStore s, bool isDark) {
  final id = s.staticTheme;
  // A terminal / user theme ignores the appearance setting and uses its own background darkness.
  final theme = selectedTerminalTheme(s);
  if (theme != null) return terminalPalette(theme, ThemeAccent.byId(s.themeAccent));
  if (id.startsWith('monet:')) {
    final preset = MonetSeedPreset.byId(id.substring(6)) ?? MonetSeedPreset.pixelBlue;
    return PixelPalette.forPreset(preset, isDark: isDark);
  }
  return PixelPalette.forPreset(MonetSeedPreset.pixelBlue, isDark: isDark);
}
