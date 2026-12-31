// The two looks of One Conduit (docs/design/2026-12-25-one-conduit-plan.md): Pixel (opaque, the Mac's
// surfaces) and Liquid Glass (the same layout on glass, Clear to Tinted). A look changes surfaces only:
// cards, the pill, buttons, panels. Colours, text, order and behaviour stay the same.
//
// Glass goes on the outer surface only. The window has one backdrop (a soft gradient painted once); glass
// surfaces are translucent fills over it, with no nested blur, so there is at most one visual-effect surface
// per window (plan invariant 19). Reduce transparency or reduce motion always shows the Pixel surfaces.

import 'dart:ui' show Brightness, PlatformDispatcher;

import 'package:flutter/widgets.dart';

import '../bridge/models.dart';
import '../theme/palette.dart';
import '../theme/pixel_theme.dart';
import '../theme/terminal_themes.dart';

/// Palette for [a]: a Monet preset, a bundled terminal theme, or Pixel Blue.
PixelPalette paletteFor(AppearanceSettings a, {Brightness? platformBrightness}) {
  final id = a.themeId ?? 'monet:pixel_blue';
  if (id.startsWith('terminal:')) {
    final t = BundledThemes.byName(id.substring(9));
    if (t != null) return terminalPalette(t, ThemeAccent.byId(null));
  }
  final isDark = switch (a.colorMode) {
    ColorMode.dark => true,
    ColorMode.light => false,
    ColorMode.system => (platformBrightness ?? PlatformDispatcher.instance.platformBrightness) == Brightness.dark,
  };
  final preset = id.startsWith('monet:') ? MonetSeedPreset.byId(id.substring(6)) : null;
  return PixelPalette.forPreset(preset ?? MonetSeedPreset.pixelBlue, isDark: isDark);
}

@immutable
class LookData {
  const LookData({this.look = AppLook.pixel, this.tint = 0.5, this.reduceTransparency = false, this.reduceMotion = false, this.compact = false});

  final AppLook look;

  /// 0 = Clear, 1 = Tinted.
  final double tint;
  final bool reduceTransparency;
  final bool reduceMotion;
  final bool compact;

  /// Glass is drawn only when chosen and allowed.
  bool get glass => look == AppLook.liquidGlass && !reduceTransparency;

  /// Opacity of a glass surface's fill: Clear still keeps text at 4.5:1 over the window backdrop.
  double get glassOpacity => 0.42 + 0.46 * tint.clamp(0.0, 1.0);

  /// Spacing scale for compact mode.
  double get density => compact ? 0.8 : 1.0;

  @override
  bool operator ==(Object other) =>
      other is LookData && other.look == look && other.tint == tint && other.reduceTransparency == reduceTransparency && other.reduceMotion == reduceMotion && other.compact == compact;

  @override
  int get hashCode => Object.hash(look, tint, reduceTransparency, reduceMotion, compact);
}

class Look extends InheritedWidget {
  const Look({super.key, required this.data, required super.child});

  final LookData data;

  static LookData of(BuildContext context) => context.dependOnInheritedWidgetOfExactType<Look>()?.data ?? const LookData();

  @override
  bool updateShouldNotify(Look oldWidget) => oldWidget.data != data;
}

extension LookContext on BuildContext {
  LookData get look => Look.of(this);
}

/// Continuous-corner (squircle) shape.
ShapeBorder lookShape(double radius) => RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(radius));

/// The decoration of one surface in the current look. [base] is the Pixel colour of that surface.
ShapeDecoration surfaceDecoration(BuildContext context, {required Color base, double radius = 24, bool outlined = false}) {
  final look = context.look;
  final p = context.palette;
  if (!look.glass) {
    return ShapeDecoration(
      color: base,
      shape: outlined ? RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(radius), side: BorderSide(color: p.outlineVariant)) : lookShape(radius),
    );
  }
  final edge = (p.isDark ? const Color(0xFFFFFFFF) : const Color(0xFF000000)).withValues(alpha: p.isDark ? 0.14 : 0.08);
  return ShapeDecoration(
    color: base.withValues(alpha: look.glassOpacity),
    shape: RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(radius), side: BorderSide(color: edge)),
  );
}

/// The three stops of the Liquid Glass backdrop. Dark palettes mix in less colour: their primary and secondary
/// containers are light enough that a stronger mix drops text under 4.5:1 (test/a11y).
List<Color> backdropColors(PixelPalette p) {
  final (a, b) = p.isDark ? (0.14, 0.18) : (0.45, 0.55);
  return [Color.lerp(p.surface, p.primaryContainer, a)!, p.surface, Color.lerp(p.surface, p.secondaryContainer, b)!];
}

/// The window backdrop: plain surface for Pixel; one soft gradient under the glass for Liquid Glass.
class LookBackdrop extends StatelessWidget {
  const LookBackdrop({super.key, required this.child});

  final Widget child;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    if (!context.look.glass) return ColoredBox(color: p.surface, child: child);
    return DecoratedBox(
      decoration: BoxDecoration(
        gradient: LinearGradient(
          begin: Alignment.topLeft,
          end: Alignment.bottomRight,
          colors: backdropColors(p),
        ),
      ),
      child: child,
    );
  }
}
