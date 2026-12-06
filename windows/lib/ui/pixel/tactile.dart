// Port of PixelTactileButtonStyle + PixelFocus: press scale, hover, disabled 0.45, keyboard-only focus ring.

import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import '../../theme/motion.dart';
import '../../theme/pixel_theme.dart';

enum FocusShape { capsule, circle, rounded }

class PixelTactile extends StatefulWidget {
  const PixelTactile({
    super.key,
    required this.builder,
    this.onTap,
    this.onDoubleTap,
    this.onSecondaryTap,
    this.enabled = true,
    this.pressedScale = 0.97,
    this.focusShape = FocusShape.capsule,
    this.focusRadius = 0,
    this.tooltip,
    this.semanticLabel,
  });

  final Widget Function(BuildContext context, bool hovered, bool pressed) builder;
  final VoidCallback? onTap;
  final VoidCallback? onDoubleTap;
  final VoidCallback? onSecondaryTap;
  final bool enabled;
  final double pressedScale;
  final FocusShape focusShape;

  /// Corner radius of the content for [FocusShape.rounded]; the ring uses radius + 5.
  final double focusRadius;
  final String? tooltip;
  final String? semanticLabel;

  @override
  State<PixelTactile> createState() => _PixelTactileState();
}

class _PixelTactileState extends State<PixelTactile> {
  bool _hovered = false;
  bool _pressed = false;
  bool _focused = false;

  bool get _active => widget.enabled && widget.onTap != null;

  void _activate() {
    if (_active) widget.onTap!();
  }

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final showRing = _focused && FocusManager.instance.highlightMode == FocusHighlightMode.traditional;
    Widget content = widget.builder(context, _hovered && _active, _pressed && _active);
    content = AnimatedScale(
      scale: _pressed && _active ? PixelMotion.pressScale(widget.pressedScale) : 1,
      duration: (_pressed ? PixelMotion.fastEffects : PixelMotion.fastSpatial).duration,
      curve: (_pressed ? PixelMotion.fastEffects : PixelMotion.fastSpatial).curve,
      child: content,
    );
    final ringShape = switch (widget.focusShape) {
      FocusShape.capsule => const StadiumBorder(),
      FocusShape.circle => const CircleBorder(),
      FocusShape.rounded => RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(widget.focusRadius + 5)),
    };
    content = Stack(clipBehavior: Clip.none, children: [
      content,
      Positioned(
        left: -5,
        top: -5,
        right: -5,
        bottom: -5,
        child: IgnorePointer(
          child: AnimatedOpacity(
            opacity: showRing ? 1 : 0,
            duration: PixelMotion.fastEffects.duration,
            child: DecoratedBox(
              decoration: ShapeDecoration(
                shape: ringShape.copyWith(side: BorderSide(color: p.onSurface.withValues(alpha: 0.92), width: 2)),
              ),
            ),
          ),
        ),
      ),
    ]);
    content = FocusableActionDetector(
      enabled: _active,
      mouseCursor: _active ? SystemMouseCursors.click : SystemMouseCursors.basic,
      onShowHoverHighlight: (v) => setState(() => _hovered = v),
      onShowFocusHighlight: (v) => setState(() => _focused = v),
      shortcuts: const {
        SingleActivator(LogicalKeyboardKey.space): ActivateIntent(),
        SingleActivator(LogicalKeyboardKey.enter): ActivateIntent(),
      },
      actions: {ActivateIntent: CallbackAction<ActivateIntent>(onInvoke: (_) => _activate())},
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onTapDown: _active ? (_) => setState(() => _pressed = true) : null,
        onTapUp: _active ? (_) => setState(() => _pressed = false) : null,
        onTapCancel: _active ? () => setState(() => _pressed = false) : null,
        onTap: _active ? _activate : null,
        onDoubleTap: _active ? widget.onDoubleTap : null,
        onSecondaryTap: widget.enabled ? widget.onSecondaryTap : null,
        child: content,
      ),
    );
    if (!widget.enabled) {
      content = Opacity(opacity: 0.45, child: IgnorePointer(child: content));
    }
    if (widget.semanticLabel != null) {
      content = Semantics(
        button: true,
        label: widget.semanticLabel,
        enabled: _active,
        excludeSemantics: true,
        onTap: _active ? _activate : null,
        child: content,
      );
    }
    return content;
  }
}

/// Colour swap animated on fastEffects (hover/selection fills).
class AnimatedFill extends StatelessWidget {
  const AnimatedFill({super.key, required this.color, required this.shape, required this.child, this.padding});

  final Color color;
  final ShapeBorder shape;
  final Widget child;
  final EdgeInsetsGeometry? padding;

  @override
  Widget build(BuildContext context) {
    return TweenAnimationBuilder<Color?>(
      tween: ColorTween(end: color),
      duration: PixelMotion.fastEffects.duration,
      curve: PixelMotion.fastEffects.curve,
      builder: (context, c, child) => Container(
        padding: padding,
        decoration: ShapeDecoration(color: c, shape: shape),
        child: child,
      ),
      child: child,
    );
  }
}
