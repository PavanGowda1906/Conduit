// Port of PixelThemeStore.swift's runtime half: dynamic colour sources (Wallpaper, Phone, Now
// Playing), the status line, palette resolution with the static fallback, and the "Match PC"
// theme sent to the phone companion. Persistent choices live in SettingsStore (Mac keys).

import 'dart:async';
import 'dart:io';
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';

import '../src/rust/api/device.dart' as dev;
import '../src/rust/api/types.dart';
import '../src/rust/api/window.dart' as win;
import '../theme/palette.dart';
import 'settings_store.dart';
import 'telemetry_store.dart';
import 'theme_resolver.dart';
import 'user_theme_library.dart';

/// MonetSeedExtractor.Seed: hue/saturation from an image.
class MonetSeed {
  const MonetSeed(this.hue, this.saturation);
  final double hue;
  final double saturation;

  ui.Color get preview => hsb(hue, saturation, 0.96);

  @override
  bool operator ==(Object other) => other is MonetSeed && other.hue == hue && other.saturation == saturation;

  @override
  int get hashCode => Object.hash(hue, saturation);
}

/// MonetSeedExtractor.seed(rgbaPixels:): saturation-weighted circular mean hue, muted.
MonetSeed? seedFromRgba(Uint8List px) {
  var sinSum = 0.0, cosSum = 0.0, wSum = 0.0, satSum = 0.0;
  for (var i = 0; i + 3 < px.length; i += 4) {
    final r = px[i] / 255, g = px[i + 1] / 255, b = px[i + 2] / 255;
    final mx = math.max(r, math.max(g, b)), mn = math.min(r, math.min(g, b));
    final d = mx - mn;
    final sat = mx > 0 ? d / mx : 0.0, val = mx;
    if (!(sat > 0.14 && val > 0.15 && val < 0.94)) continue;
    var hue = 0.0;
    if (d > 0) {
      if (mx == r) {
        hue = ((g - b) / d).remainder(6);
      } else if (mx == g) {
        hue = (b - r) / d + 2;
      } else {
        hue = (r - g) / d + 4;
      }
      hue /= 6;
      if (hue < 0) hue += 1;
    }
    final rad = hue * 2 * math.pi;
    final w = sat * (0.5 + 0.5 * val);
    sinSum += math.sin(rad) * w;
    cosSum += math.cos(rad) * w;
    satSum += sat * w;
    wSum += w;
  }
  if (wSum <= 0) return null;
  var mean = math.atan2(sinSum / wSum, cosSum / wSum);
  if (mean < 0) mean += 2 * math.pi;
  final muted = ((satSum / wSum) * 0.58).clamp(0.24, 0.44);
  return MonetSeed(mean / (2 * math.pi), muted);
}

/// Decodes an image scaled to 16×16 (as the Mac draws into a 16×16 context) and extracts a seed.
Future<MonetSeed?> seedFromImageBytes(Uint8List encoded) async {
  try {
    final codec = await ui.instantiateImageCodec(encoded, targetWidth: 16, targetHeight: 16);
    final frame = await codec.getNextFrame();
    final data = await frame.image.toByteData(format: ui.ImageByteFormat.rawStraightRgba);
    frame.image.dispose();
    return data == null ? null : seedFromRgba(data.buffer.asUint8List());
  } catch (_) {
    return null;
  }
}

enum DynamicThemeSource {
  off('off', 'Off', 'close'),
  wallpaper('wallpaper', 'Wallpaper', 'wallpaper'),
  phone('phone', 'Phone', 'smartphone'),
  nowPlaying('now_playing', 'Now Playing', 'music_note');

  const DynamicThemeSource(this.id, this.displayName, this.icon);
  final String id;
  final String displayName;
  final String icon;

  static DynamicThemeSource byId(String? id) => values.firstWhere((v) => v.id == id, orElse: () => off);
}

class ThemeStore extends ChangeNotifier {
  ThemeStore(this.settings, this.telemetry) {
    instance = this;
    settings.addListener(_onSettings);
    telemetry.addListener(_onTelemetry);
    UserThemeLibrary.instance.addListener(_onLibrary);
    ui.PlatformDispatcher.instance.onPlatformBrightnessChanged = () {
      _cache.clear();
      notifyListeners();
      _syncPcTheme();
    };
    _lastSource = source;
    _updateLifecycle();
  }

  /// The live store (for code without a BuildContext, e.g. resolvePalette); set on creation.
  static ThemeStore? instance;

  final SettingsStore settings;
  final TelemetryStore telemetry;

  MonetSeed? wallpaperSeed;
  String wallpaperStatus = '';
  bool _wallpaperReading = false;
  String? _wallpaperKey;
  Timer? _wallpaperTimer;

  MonetSeed? artworkSeed;
  int? _artworkDigest;

  bool phoneConnected = false;
  bool phoneUnsupported = false;

  DynamicThemeSource _lastSource = DynamicThemeSource.off;
  final Map<String, PixelPalette> _cache = {};
  Timer? _syncTimer;
  String? _lastSent;

  DynamicThemeSource get source => DynamicThemeSource.byId(settings.dynamicSource);
  bool get _hasPhone => settings.lastPhoneTones.length == 65;

  bool get isDynamicActive => switch (source) {
        DynamicThemeSource.off => false,
        DynamicThemeSource.wallpaper => wallpaperSeed != null,
        DynamicThemeSource.phone => _hasPhone,
        DynamicThemeSource.nowPlaying => artworkSeed != null,
      };

  /// Dark/light forced by the active terminal / user theme, which defines its own background.
  bool? get forcedIsDark => isDynamicActive ? null : selectedTerminalTheme(settings)?.isDark;

  String get staticThemeDisplayName {
    final id = settings.staticTheme;
    if (id.startsWith('terminal:')) return id.substring(9);
    if (id.startsWith('custom:')) {
      final path = id.substring(7);
      final known = UserThemeLibrary.instance.entry(path)?.displayName;
      if (known != null) return known;
      final base = path.split(RegExp(r'[\\/]')).last;
      final dot = base.lastIndexOf('.');
      return dot > 0 ? base.substring(0, dot) : base;
    }
    if (id.startsWith('monet:')) return (MonetSeedPreset.byId(id.substring(6)) ?? MonetSeedPreset.pixelBlue).displayName;
    return 'Pixel Blue';
  }

  String get statusLine {
    final fallback = 'Using $staticThemeDisplayName';
    switch (source) {
      case DynamicThemeSource.off:
        return 'Dynamic color is off. $fallback.';
      case DynamicThemeSource.wallpaper:
        if (wallpaperSeed != null && !_wallpaperReading && wallpaperStatus.isEmpty) return '$fallback.';
        if (_wallpaperReading) return 'Reading your desktop wallpaper…';
        return wallpaperStatus.startsWith('ready:')
            ? 'Following your desktop wallpaper (${wallpaperStatus.substring(6)}).'
            : '${wallpaperStatus.isEmpty ? '' : '$wallpaperStatus. '}$fallback.';
      case DynamicThemeSource.phone:
        if (phoneUnsupported && !_hasPhone) {
          return "Your phone doesn't share Material You colors (needs Android 12+ and an updated Conduit app). $fallback.";
        }
        if (!_hasPhone) return 'Connect your phone to pick up its Material You colors. $fallback.';
        return phoneConnected ? "Following your phone's Material You colors." : 'Phone offline. Keeping its last colors.';
      case DynamicThemeSource.nowPlaying:
        return artworkSeed != null ? "Following the album art of what's playing." : 'Nothing playing with artwork. $fallback.';
    }
  }

  bool get _systemDark => ui.PlatformDispatcher.instance.platformBrightness == ui.Brightness.dark;

  bool get _preferDark => switch (AppearancePreference.byId(settings.appearance)) {
        AppearancePreference.dark => true,
        AppearancePreference.light => false,
        AppearancePreference.system => _systemDark,
      };

  PixelPalette get palette {
    final dark = _preferDark;
    final String key;
    if (isDynamicActive) {
      key = switch (source) {
        DynamicThemeSource.wallpaper => 'w|$dark|${wallpaperSeed!.hue}|${wallpaperSeed!.saturation}',
        DynamicThemeSource.nowPlaying => 'm|$dark|${artworkSeed!.hue}|${artworkSeed!.saturation}',
        _ => 'p|$dark|${settings.lastPhoneTones.hashCode}',
      };
    } else {
      final t = selectedTerminalTheme(settings);
      key = 's|$dark|${settings.staticTheme}|${settings.themeAccent}|${settings.dynamicSource}|${t == null ? '' : UserThemeEntry.hexSig(t)}';
    }
    final hit = _cache[key];
    if (hit != null) return hit;
    final PixelPalette p;
    final seed = source == DynamicThemeSource.wallpaper ? wallpaperSeed : artworkSeed;
    if (isDynamicActive && source != DynamicThemeSource.phone && seed != null) {
      p = PixelPalette.derive(hue: seed.hue, saturation: seed.saturation, seedHex: hexOf(seed.preview), isDark: dark);
    } else if (isDynamicActive) {
      p = phonePalette(settings.lastPhoneTones, dark) ?? PixelPalette.forPreset(MonetSeedPreset.pixelBlue, isDark: dark);
    } else {
      p = resolveStaticPalette(settings, dark);
    }
    if (_cache.length > 8) _cache.clear();
    return _cache[key] = p;
  }

  // --- Lifecycle ---------------------------------------------------------------------------

  void _onLibrary() {
    if (!settings.staticTheme.startsWith('custom:')) return;
    _cache.clear();
    notifyListeners();
    _syncPcTheme();
  }

  void _onSettings() {
    final s = source;
    if (s != _lastSource) {
      _lastSource = s;
      _updateLifecycle();
    }
    notifyListeners();
    _syncPcTheme();
  }

  void _updateLifecycle() {
    if (source == DynamicThemeSource.wallpaper) {
      _wallpaperTimer ??= Timer.periodic(const Duration(seconds: 20), (_) => refreshWallpaper());
      refreshWallpaper();
    } else {
      _wallpaperTimer?.cancel();
      _wallpaperTimer = null;
      _wallpaperKey = null;
      wallpaperStatus = '';
    }
    if (source != DynamicThemeSource.nowPlaying && artworkSeed != null) {
      artworkSeed = null;
      _artworkDigest = null;
    }
    if (source == DynamicThemeSource.nowPlaying) _onTelemetry();
  }

  /// Re-reads the desktop wallpaper (also on window focus); `force` re-reads an unchanged file.
  Future<void> refreshWallpaper({bool force = false}) async {
    if (source != DynamicThemeSource.wallpaper) return;
    String? path;
    try {
      path = win.desktopWallpaperPath();
    } catch (_) {
      path = null;
    }
    if (path == null) {
      _setWallpaper(null, Platform.isWindows ? "Windows didn't report a desktop picture (a solid colour or slideshow?)" : "This system didn't report a desktop picture");
      return;
    }
    final f = File(path);
    DateTime? modified;
    try {
      modified = f.statSync().modified;
    } catch (_) {}
    final key = '$path|${modified?.millisecondsSinceEpoch ?? 0}';
    if (!force && key == _wallpaperKey) return;
    _wallpaperKey = key;
    if (!f.existsSync()) {
      final name = path.split(RegExp(r'[\\/]')).last;
      _setWallpaper(null, "Your wallpaper ($name) was moved or deleted, so Conduit can't read its colors. Choose it again in Settings › Personalization, then tap Re-read");
      return;
    }
    if (wallpaperSeed == null) {
      _wallpaperReading = true;
      notifyListeners();
    }
    MonetSeed? seed;
    try {
      seed = await seedFromImageBytes(await f.readAsBytes());
    } catch (_) {
      seed = null;
    }
    _wallpaperReading = false;
    if (source != DynamicThemeSource.wallpaper) return;
    if (seed == null) {
      _setWallpaper(null, "Couldn't read the desktop picture or it has too little color to pick a seed");
    } else {
      final base = path.split(RegExp(r'[\\/]')).last;
      final dot = base.lastIndexOf('.');
      _setWallpaper(seed, 'ready:${dot > 0 ? base.substring(0, dot) : base}');
    }
  }

  void _setWallpaper(MonetSeed? seed, String status) {
    // A failed re-read keeps the last good seed, as the Mac does.
    if (seed != null) wallpaperSeed = seed;
    wallpaperStatus = status;
    _wallpaperReading = false;
    notifyListeners();
    _syncPcTheme();
  }

  void _onTelemetry() {
    final th = telemetry.phoneTheme;
    final synced = telemetry.battery != null;
    var changed = false;
    if (phoneConnected != synced) {
      phoneConnected = synced;
      changed = true;
    }
    final unsupported = th == null ? synced : !th.available;
    if (unsupported != phoneUnsupported) {
      phoneUnsupported = unsupported;
      changed = true;
    }
    // Now Playing seed.
    final m = telemetry.media;
    final art = telemetry.artwork;
    if (source != DynamicThemeSource.nowPlaying || m == null || !m.isPlaying || art == null || art.isEmpty) {
      if (artworkSeed != null) {
        artworkSeed = null;
        _artworkDigest = null;
        changed = true;
      }
    } else {
      final digest = Object.hashAll(art.length > 4096 ? art.sublist(0, 4096) : art) ^ art.length;
      if (digest != _artworkDigest) {
        _artworkDigest = digest;
        seedFromImageBytes(art).then((seed) {
          if (source != DynamicThemeSource.nowPlaying || _artworkDigest != digest) return;
          artworkSeed = seed;
          notifyListeners();
          _syncPcTheme();
        });
      }
    }
    if (changed) notifyListeners();
    _syncPcTheme();
  }

  // --- Match PC on the phone ---------------------------------------------------------------

  void _syncPcTheme() {
    if (telemetry.battery == null) return;
    final p = palette;
    final name = isDynamicActive ? '${source.displayName} colors' : staticThemeDisplayName;
    final colors = [
      p.surface, p.surfaceContainerLowest, p.surfaceContainerLow, p.surfaceContainer, p.surfaceContainerHigh,
      p.surfaceContainerHighest, p.primary, p.onPrimary, p.primaryContainer, p.onPrimaryContainer,
      p.secondaryContainer, p.onSecondaryContainer, p.onSurface, p.onSurfaceVariant, p.outline, p.outlineVariant,
      p.error, p.errorContainer, p.onErrorContainer, p.primaryContainer,
    ].map((c) => c.toARGB32() & 0xFFFFFF).toList();
    final trimmed = name.length > 128 ? name.substring(0, 128) : name;
    final sig = '$trimmed|${p.isDark}|${colors.join(',')}';
    if (sig == _lastSent) return;
    _syncTimer?.cancel();
    _syncTimer = Timer(const Duration(milliseconds: 250), () async {
      try {
        await dev.setPcTheme(name: trimmed, isDark: p.isDark, colors: colors);
        _lastSent = sig;
      } on BridgeError {
        // Older companion or dropped tunnel: the next change retries.
      }
    });
  }

  @override
  void dispose() {
    settings.removeListener(_onSettings);
    telemetry.removeListener(_onTelemetry);
    UserThemeLibrary.instance.removeListener(_onLibrary);
    _wallpaperTimer?.cancel();
    _syncTimer?.cancel();
    super.dispose();
  }
}
