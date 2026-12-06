import 'package:flutter/widgets.dart';

import 'motion.dart';
import 'palette.dart';

/// Provides the current [PixelPalette] to the tree (the Mac app's `\.pixelPalette` environment).
class PixelTheme extends InheritedWidget {
  const PixelTheme({super.key, required this.palette, required super.child});

  final PixelPalette palette;

  static PixelPalette of(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<PixelTheme>()?.palette ?? PixelPalette.pixelBlueDark;

  @override
  bool updateShouldNotify(PixelTheme oldWidget) => oldWidget.palette != palette;
}

/// Cross-fades every role when the palette changes (defaultEffects), like the Mac workspace.
class AnimatedPixelTheme extends ImplicitlyAnimatedWidget {
  AnimatedPixelTheme({super.key, required this.palette, required this.child})
      : super(duration: PixelMotion.defaultEffects.duration, curve: PixelMotion.defaultEffects.curve);

  final PixelPalette palette;
  final Widget child;

  @override
  AnimatedWidgetBaseState<AnimatedPixelTheme> createState() => _AnimatedPixelThemeState();
}

class _PaletteTween extends Tween<PixelPalette> {
  _PaletteTween({super.begin});

  @override
  PixelPalette lerp(double t) => PixelPalette.lerp(begin!, end!, t);
}

class _AnimatedPixelThemeState extends AnimatedWidgetBaseState<AnimatedPixelTheme> {
  _PaletteTween? _palette;

  @override
  void forEachTween(TweenVisitor<dynamic> visitor) {
    _palette = visitor(_palette, widget.palette, (v) => _PaletteTween(begin: v as PixelPalette)) as _PaletteTween?;
  }

  @override
  Widget build(BuildContext context) => PixelTheme(palette: _palette!.evaluate(animation), child: widget.child);
}

extension PixelThemeContext on BuildContext {
  PixelPalette get palette => PixelTheme.of(this);
}
