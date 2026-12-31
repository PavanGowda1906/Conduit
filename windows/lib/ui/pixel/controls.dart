// Port of PixelSwitch, PixelSlider, PixelSegmentedButtons, PixelFilterChip, PixelQuickTile,
// PixelMorphIcon and PixelPulseDot.

import 'dart:math' as math;

import 'package:flutter/scheduler.dart';
import 'package:flutter/widgets.dart';

import '../../theme/motion.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import 'tactile.dart';

/// Outlined/filled glyph cross-fade; the filled glyph scales 0.86 -> 1.
class PixelMorphIcon extends StatelessWidget {
  const PixelMorphIcon(this.icon, {super.key, required this.filled, this.size = 20, this.color, this.weight = IconWeight.medium});

  final String icon;
  final bool filled;
  final double size;
  final Color? color;
  final IconWeight weight;

  @override
  Widget build(BuildContext context) {
    final d = PixelMotion.fastEffects.duration;
    return SizedBox(
      width: size,
      height: size,
      child: Stack(alignment: Alignment.center, children: [
        AnimatedOpacity(opacity: filled ? 0 : 1, duration: d, child: PixelIcon(icon, size: size, weight: weight, color: color)),
        AnimatedOpacity(
          opacity: filled ? 1 : 0,
          duration: d,
          child: AnimatedScale(
            scale: filled || PixelMotion.reduceMotion ? 1 : 0.86,
            duration: d,
            child: PixelIcon(icon, size: size, weight: weight, filled: true, color: color),
          ),
        ),
      ]),
    );
  }
}

class PixelSwitch extends StatefulWidget {
  const PixelSwitch({super.key, required this.value, required this.onChanged, this.enabled = true});

  final bool value;
  final ValueChanged<bool>? onChanged;
  final bool enabled;

  @override
  State<PixelSwitch> createState() => _PixelSwitchState();
}

class _PixelSwitchState extends State<PixelSwitch> {
  bool _pressed = false;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final on = widget.value;
    final spring = PixelMotion.fastSpatial;
    final track = on ? p.primaryContainer : p.surfaceContainerHighest;
    final thumbH = on ? 24.0 : 20.0;
    final thumbW = _pressed ? 28.0 : thumbH;
    final inset = on ? 4.0 : 6.0;
    return PixelTactile(
      enabled: widget.enabled && widget.onChanged != null,
      onTap: () => widget.onChanged?.call(!on),
      pressedScale: 1,
      semanticLabel: on ? 'On' : 'Off',
      builder: (context, _, pressed) {
        if (pressed != _pressed) {
          WidgetsBinding.instance.addPostFrameCallback((_) {
            if (mounted) setState(() => _pressed = pressed);
          });
        }
        return AnimatedContainer(
          duration: spring.duration,
          curve: spring.curve,
          width: 52,
          height: 32,
          decoration: ShapeDecoration(color: track, shape: const StadiumBorder()),
          child: Stack(children: [
            AnimatedPositioned(
              duration: spring.duration,
              curve: spring.curve,
              left: on ? 52 - inset - thumbW : inset,
              top: (32 - thumbH) / 2,
              width: thumbW,
              height: thumbH,
              child: AnimatedContainer(
                duration: spring.duration,
                curve: spring.curve,
                decoration: ShapeDecoration(color: on ? p.onPrimaryContainer : p.outline, shape: const StadiumBorder()),
                child: Center(child: PixelIcon(on ? 'check' : 'close', size: 14, weight: IconWeight.bold, color: track)),
              ),
            ),
          ]),
        );
      },
    );
  }
}

class PixelSlider extends StatelessWidget {
  const PixelSlider({super.key, required this.value, required this.min, required this.max, this.step, this.stops = 0, required this.onChanged});

  final double value;
  final double min;
  final double max;
  final double? step;
  final int stops;
  final ValueChanged<double> onChanged;

  double _snap(double v) {
    final s = step;
    final clamped = v.clamp(min, max).toDouble();
    if (s == null || s <= 0) return clamped;
    return (min + ((clamped - min) / s).round() * s).clamp(min, max).toDouble();
  }

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return LayoutBuilder(builder: (context, c) {
      final w = c.maxWidth;
      final frac = max > min ? ((value - min) / (max - min)).clamp(0.0, 1.0) : 0.0;
      final thumbX = 8 + frac * (w - 16);
      void setFrom(double dx) => onChanged(_snap(min + ((dx - 8) / (w - 16)).clamp(0.0, 1.0) * (max - min)));
      return GestureDetector(
        behavior: HitTestBehavior.opaque,
        onTapDown: (d) => setFrom(d.localPosition.dx),
        onHorizontalDragUpdate: (d) => setFrom(d.localPosition.dx),
        child: SizedBox(
          height: 30,
          child: Stack(clipBehavior: Clip.none, children: [
            Positioned(left: 0, right: 0, top: 7, height: 16, child: DecoratedBox(decoration: ShapeDecoration(color: p.surfaceContainerHighest, shape: const StadiumBorder()))),
            Positioned(left: 0, top: 7, height: 16, width: math.max(thumbX + 2, 16), child: DecoratedBox(decoration: ShapeDecoration(color: p.primaryContainer, shape: const StadiumBorder()))),
            for (var i = 0; i < stops; i++)
              Builder(builder: (context) {
                final f = stops == 1 ? 0.0 : i / (stops - 1);
                final x = 8 + f * (w - 16);
                final below = f <= frac;
                return Positioned(
                  left: x - 2,
                  top: 13,
                  width: 4,
                  height: 4,
                  child: DecoratedBox(
                    decoration: BoxDecoration(
                      shape: BoxShape.circle,
                      color: below ? p.onPrimaryContainer.withValues(alpha: 0.45) : p.outline.withValues(alpha: 0.55),
                    ),
                  ),
                );
              }),
            Positioned(left: thumbX - 6, top: 1, width: 12, height: 28, child: DecoratedBox(decoration: ShapeDecoration(color: p.surfaceContainer, shape: const StadiumBorder()))),
            Positioned(left: thumbX - 3, top: 1, width: 6, height: 28, child: DecoratedBox(decoration: ShapeDecoration(color: p.primaryContainer, shape: const StadiumBorder()))),
          ]),
        ),
      );
    });
  }
}

/// Connected segmented control with a gliding active capsule.
class PixelSegmentedButtons<T> extends StatelessWidget {
  const PixelSegmentedButtons({
    super.key,
    required this.options,
    required this.selected,
    required this.label,
    required this.onSelect,
    this.height = 36,
    this.fillWidth = true,
    this.trackColor,
  });

  final List<T> options;
  final T selected;
  final String Function(T) label;
  final ValueChanged<T> onSelect;
  final double height;
  final bool fillWidth;
  final Color? trackColor;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final spring = PixelMotion.fastSpatial;
    Widget segment(T o) {
      final active = o == selected;
      return PixelTactile(
        onTap: () => onSelect(o),
        semanticLabel: label(o),
        builder: (context, _, _) => AnimatedContainer(
          duration: spring.duration,
          curve: spring.curve,
          height: height,
          width: fillWidth ? double.infinity : null,
          padding: EdgeInsets.symmetric(horizontal: fillWidth ? 8 : 14),
          decoration: ShapeDecoration(color: active ? p.primaryContainer : const Color(0x00000000), shape: const StadiumBorder()),
          child: Row(mainAxisSize: MainAxisSize.min, mainAxisAlignment: MainAxisAlignment.center, children: [
            AnimatedSize(
              duration: spring.duration,
              curve: spring.curve,
              child: active
                  ? Padding(padding: const EdgeInsets.only(right: 5), child: PixelIcon('check', size: 14, weight: IconWeight.bold, color: p.onPrimaryContainer))
                  : const SizedBox.shrink(),
            ),
            Flexible(
              child: Text(label(o), maxLines: 1, overflow: TextOverflow.ellipsis,
                  style: PixelType.labelMedium.copyWith(color: active ? p.onPrimaryContainer : p.onSurfaceVariant)),
            ),
          ]),
        ),
      );
    }

    return Container(
      padding: const EdgeInsets.all(4),
      decoration: ShapeDecoration(color: trackColor ?? p.surfaceContainer, shape: const StadiumBorder()),
      child: Row(mainAxisSize: fillWidth ? MainAxisSize.max : MainAxisSize.min, children: [
        for (var i = 0; i < options.length; i++) ...[
          if (i > 0) const SizedBox(width: 4),
          fillWidth ? Expanded(child: segment(options[i])) : segment(options[i]),
        ],
      ]),
    );
  }
}

class PixelFilterChip extends StatelessWidget {
  const PixelFilterChip(
    this.title, {
    super.key,
    required this.selected,
    required this.onTap,
    this.icon,
    this.badge,
    this.showCheckmark = true,
  });

  final String title;
  final bool selected;
  final VoidCallback onTap;
  final String? icon;
  final String? badge;
  final bool showCheckmark;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final spring = PixelMotion.fastSpatial;
    return PixelTactile(
      onTap: onTap,
      semanticLabel: title,
      builder: (context, hovered, _) => AnimatedFill(
        color: selected ? (hovered ? p.primary : p.primaryContainer) : (hovered ? p.surfaceContainerHigh : p.surfaceContainer),
        shape: const StadiumBorder(),
        padding: const EdgeInsets.symmetric(horizontal: 14),
        child: SizedBox(
          height: 36,
          child: Row(mainAxisSize: MainAxisSize.min, children: [
            if (selected && showCheckmark)
              Padding(padding: const EdgeInsets.only(right: 6), child: PixelIcon('check', size: 15, weight: IconWeight.bold, color: p.onPrimaryContainer))
            else if (icon != null)
              Padding(
                padding: const EdgeInsets.only(right: 6),
                child: PixelMorphIcon(icon!, filled: selected, size: 16, color: selected ? p.onPrimaryContainer : p.onSurface),
              ),
            Text(title, style: PixelType.labelMedium.copyWith(color: selected ? p.onPrimaryContainer : p.onSurface)),
            if (badge != null) ...[
              const SizedBox(width: 6),
              AnimatedContainer(
                duration: spring.duration,
                padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                decoration: ShapeDecoration(
                  color: selected ? p.onPrimaryContainer.withValues(alpha: 0.14) : p.surfaceContainerHighest,
                  shape: const StadiumBorder(),
                ),
                child: Text(badge!, style: PixelType.numeric(11, weight: 600).copyWith(color: selected ? p.onPrimaryContainer : p.onSurfaceVariant)),
              ),
            ],
          ]),
        ),
      ),
    );
  }
}

/// Quick Settings tile: corner 28 off / 20 on, active fill primaryContainer.
class PixelQuickTile extends StatelessWidget {
  const PixelQuickTile({super.key, required this.title, required this.subtitle, required this.icon, required this.active, required this.onTap, this.enabled = true});

  final String title;
  final String subtitle;
  final String icon;
  final bool active;
  final VoidCallback onTap;
  final bool enabled;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final spring = PixelMotion.fastSpatial;
    return PixelTactile(
      onTap: onTap,
      enabled: enabled,
      pressedScale: 0.96,
      focusShape: FocusShape.rounded,
      focusRadius: active ? 20 : 28,
      semanticLabel: title,
      builder: (context, hovered, _) => TweenAnimationBuilder<double>(
        tween: Tween(end: active ? 20 : 28),
        duration: spring.duration,
        curve: spring.curve,
        builder: (context, r, child) => AnimatedFill(
          color: active ? (hovered ? p.primary : p.primaryContainer) : (hovered ? p.surfaceContainerHighest : p.surfaceContainerHigh),
          shape: RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(r)),
          padding: const EdgeInsets.symmetric(horizontal: 14),
          child: child!,
        ),
        child: SizedBox(
          height: 68,
          child: Row(children: [
            AnimatedContainer(
              duration: PixelMotion.defaultEffects.duration,
              width: 40,
              height: 40,
              decoration: BoxDecoration(shape: BoxShape.circle, color: active ? p.onPrimaryContainer.withValues(alpha: 0.14) : p.surfaceContainerLow),
              child: Center(child: PixelMorphIcon(icon, filled: active, size: 20, color: active ? p.onPrimaryContainer : p.onSurfaceVariant)),
            ),
            const SizedBox(width: 12),
            Expanded(
              child: Column(mainAxisAlignment: MainAxisAlignment.center, crossAxisAlignment: CrossAxisAlignment.start, children: [
                Text(title, maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.labelLarge.copyWith(color: active ? p.onPrimaryContainer : p.onSurface)),
                const SizedBox(height: 2),
                Text(subtitle, maxLines: 1, overflow: TextOverflow.ellipsis,
                    style: PixelType.labelSmall.copyWith(color: active ? p.onPrimaryContainer.withValues(alpha: 0.82) : p.onSurfaceVariant)),
              ]),
            ),
          ]),
        ),
      ),
    );
  }
}

/// Pulsing status dot (1.4 s sine halo); frozen under Reduce Motion.
class PixelPulseDot extends StatefulWidget {
  const PixelPulseDot({super.key, required this.color, this.size = 8, this.pulsing = false});

  final Color color;
  final double size;
  final bool pulsing;

  @override
  State<PixelPulseDot> createState() => _PixelPulseDotState();
}

class _PixelPulseDotState extends State<PixelPulseDot> with SingleTickerProviderStateMixin {
  late final Ticker _ticker = createTicker((e) => setState(() => _t = e.inMicroseconds / 1e6));
  double _t = 0;

  @override
  void initState() {
    super.initState();
    _sync();
  }

  @override
  void didUpdateWidget(PixelPulseDot old) {
    super.didUpdateWidget(old);
    _sync();
  }

  void _sync() {
    final run = widget.pulsing && !PixelMotion.reduceMotion;
    if (run && !_ticker.isActive) _ticker.start();
    if (!run && _ticker.isActive) _ticker.stop();
  }

  @override
  void dispose() {
    _ticker.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final s = widget.size;
    final wave = widget.pulsing && !PixelMotion.reduceMotion ? (math.sin(_t / 1.4 * 2 * math.pi) + 1) / 2 : 0.0;
    return SizedBox(
      width: s * 1.5,
      height: s * 1.5,
      child: CustomPaint(painter: _PulsePainter(widget.color, s, wave)),
    );
  }
}

class _PulsePainter extends CustomPainter {
  _PulsePainter(this.color, this.size, this.wave);

  final Color color;
  final double size;
  final double wave;

  @override
  void paint(Canvas canvas, Size box) {
    final c = box.center(Offset.zero);
    if (wave > 0) {
      canvas.drawCircle(c, size / 2 + wave * size * 0.45, Paint()..color = color.withValues(alpha: 0.35 * (1 - wave)));
    }
    canvas.drawCircle(c, size / 2, Paint()..color = color);
  }

  @override
  bool shouldRepaint(_PulsePainter o) => o.wave != wave || o.color != color;
}
