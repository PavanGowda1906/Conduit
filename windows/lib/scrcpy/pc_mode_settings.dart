// The PC Mode card's settings (port of PcModeSettings in Helpers/PcModeCore.swift), stored under the
// Mac's key `conduit.pcMode.options` as a map with the Mac's field names (fixedWidth, fixedHeight,
// fixedDpi, density, style, screenID, audioEnabled). `moveAppsToPhoneOnClose` and `rightClick` are
// kept by SettingsStore under `conduit.pcMode.moveAppsToPhone` / `conduit.pcMode.rightClick` (the
// Settings screen owns them), so they are not duplicated here.
//
// PC Mode itself (launch, taskbar, freeform guard) is ported separately; this is the card's model.

enum DesktopDensity {
  compact(0.65),
  standard(0.75),
  large(0.9);

  const DesktopDensity(this.factor);

  /// Multiplies the pixel-per-point DPI (160 x screen pixels per point).
  final double factor;
}

enum DesktopWindowStyle { fullScreen, windowed }

class PcModeResolution {
  const PcModeResolution.matchScreen() : width = null, height = null, dpi = null;
  const PcModeResolution.fixed(int this.width, int this.height, int this.dpi);

  final int? width;
  final int? height;
  final int? dpi;
  bool get isMatchScreen => width == null;

  @override
  bool operator ==(Object other) => other is PcModeResolution && other.width == width && other.height == height && other.dpi == dpi;
  @override
  int get hashCode => Object.hash(width, height, dpi);
}

class PcModeSettings {
  const PcModeSettings({
    this.resolution = const PcModeResolution.matchScreen(),
    this.density = DesktopDensity.standard,
    this.style = DesktopWindowStyle.fullScreen,
    this.screenId,
    this.audioEnabled = true,
  });

  static const settingsKey = 'conduit.pcMode.options';
  static bool _inSize(int v) => v >= 320 && v <= 7680;
  static bool _inDpi(int v) => v >= 72 && v <= 640;

  final PcModeResolution resolution;
  final DesktopDensity density;
  final DesktopWindowStyle style;

  /// The chosen screen (Mac: `NSScreenNumber`; here the screen_retriever display id); null is main.
  final String? screenId;
  final bool audioEnabled;

  /// Unknown or invalid values fall back to the defaults instead of failing the whole decode.
  factory PcModeSettings.fromJson(Object? json) {
    if (json is! Map) return const PcModeSettings();
    final w = json['fixedWidth'], h = json['fixedHeight'], d = json['fixedDpi'];
    final res = w is int && h is int && d is int && _inSize(w) && _inSize(h) && _inDpi(d)
        ? PcModeResolution.fixed(w, h, d)
        : const PcModeResolution.matchScreen();
    final screen = json['screenID'];
    final audio = json['audioEnabled'];
    return PcModeSettings(
      resolution: res,
      density: DesktopDensity.values.firstWhere((v) => v.name == json['density'], orElse: () => DesktopDensity.standard),
      style: DesktopWindowStyle.values.firstWhere((v) => v.name == json['style'], orElse: () => DesktopWindowStyle.fullScreen),
      screenId: screen == null ? null : '$screen',
      audioEnabled: audio is bool ? audio : true,
    );
  }

  Map<String, Object?> toJson() => {
        if (!resolution.isMatchScreen) ...{'fixedWidth': resolution.width, 'fixedHeight': resolution.height, 'fixedDpi': resolution.dpi},
        'density': density.name,
        'style': style.name,
        if (screenId != null) 'screenID': screenId,
        'audioEnabled': audioEnabled,
      };

  PcModeSettings copyWith({PcModeResolution? resolution, DesktopDensity? density, DesktopWindowStyle? style, String? screenId, bool clearScreen = false, bool? audioEnabled}) =>
      PcModeSettings(
        resolution: resolution ?? this.resolution,
        density: density ?? this.density,
        style: style ?? this.style,
        screenId: clearScreen ? null : (screenId ?? this.screenId),
        audioEnabled: audioEnabled ?? this.audioEnabled,
      );

  /// The Match Screen size for a screen's visible area (logical px) and scale, as
  /// `DesktopDisplayPlanner.plan(.matchScreen)` computes it: 48 px taskbar strip (and a 28 px title
  /// bar when windowed) reserved, capped at the 3840x2160 encoder limit, both sides rounded down to
  /// a multiple of 16; dpi = 160 x pixels-per-point x density. Null when too small.
  static ({int width, int height, int dpi})? matchScreenPlan({
    required double visibleWidth,
    required double visibleHeight,
    required double scale,
    DesktopDensity density = DesktopDensity.standard,
    DesktopWindowStyle style = DesktopWindowStyle.fullScreen,
  }) {
    final s = scale < 1 ? 1.0 : scale;
    final availW = visibleWidth;
    final availH = visibleHeight - 48 - (style == DesktopWindowStyle.windowed ? 28 : 0);
    if (availW < 160 || availH < 160) return null;
    var pxW = (availW * s).floor();
    var pxH = (availH * s).floor();
    var mustFill = false;
    if (pxW > 3840 || pxH > 2160) {
      final f = (3840 / pxW) < (2160 / pxH) ? 3840 / pxW : 2160 / pxH;
      pxW = (pxW * f).floor();
      pxH = (pxH * f).floor();
      mustFill = true;
    }
    pxW -= pxW % 16;
    pxH -= pxH % 16;
    if (pxW < 320 || pxH < 320) return null;
    double winW = pxW / s, winH = pxH / s;
    if (!(winW <= availW && winH <= availH && !mustFill)) {
      final k = (availW / pxW) < (availH / pxH) ? availW / pxW : availH / pxH;
      winW = (pxW * k).floorToDouble();
      winH = (pxH * k).floorToDouble();
    }
    winW = winW.floorToDouble();
    final ppp = pxW / winW;
    final dpi = (160 * ppp * density.factor).round().clamp(72, 640);
    return (width: pxW, height: pxH, dpi: dpi);
  }
}
