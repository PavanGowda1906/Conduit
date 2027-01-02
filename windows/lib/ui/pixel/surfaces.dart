// Port of PixelCard, PixelSegmentedGroup/PixelGroupRow, PixelEmptyState, banners and status chips.

import 'package:flutter/widgets.dart';

import '../../design/look.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import 'buttons.dart';

/// Continuous-corner (squircle) shape, SwiftUI `RoundedRectangle(style: .continuous)`.
ShapeBorder squircle(double r) => RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(r));

class PixelCard extends StatelessWidget {
  const PixelCard({super.key, required this.child, this.radius = 24, this.padding = 20, this.color});

  final Widget child;
  final double radius;
  final double padding;
  final Color? color;

  @override
  Widget build(BuildContext context) {
    return Container(
      width: double.infinity,
      padding: EdgeInsets.all(padding),
      // Pixel: the opaque card. Liquid Glass: the same card as a glass surface (design/look.dart).
      decoration: surfaceDecoration(context, base: color ?? context.palette.surfaceContainerHigh, radius: radius),
      child: Align(alignment: AlignmentDirectional.topStart, child: child),
    );
  }
}

enum SegmentPosition {
  single,
  first,
  middle,
  last;

  static SegmentPosition of(int index, int count) {
    if (count <= 1) return single;
    if (index == 0) return first;
    if (index == count - 1) return last;
    return middle;
  }

  /// Outer 24, inner 6, circular arcs (PixelUnevenRoundedRectangle).
  BorderRadius get radius {
    const o = Radius.circular(24), i = Radius.circular(6);
    return switch (this) {
      single => const BorderRadius.all(o),
      first => const BorderRadius.only(topLeft: o, topRight: o, bottomLeft: i, bottomRight: i),
      middle => const BorderRadius.all(i),
      last => const BorderRadius.only(topLeft: i, topRight: i, bottomLeft: o, bottomRight: o),
    };
  }
}

/// Android 16 grouped list: rows 2 px apart.
class PixelSegmentedGroup extends StatelessWidget {
  const PixelSegmentedGroup({super.key, required this.children});

  final List<Widget> children;

  @override
  Widget build(BuildContext context) {
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      for (var i = 0; i < children.length; i++) ...[if (i > 0) const SizedBox(height: 2), children[i]],
    ]);
  }
}

class PixelGroupRow extends StatefulWidget {
  const PixelGroupRow({
    super.key,
    required this.position,
    required this.child,
    this.padding = const EdgeInsets.fromLTRB(16, 14, 16, 14),
    this.baseColor,
    this.useHighestOnHover = false,
  });

  final SegmentPosition position;
  final Widget child;
  final EdgeInsets padding;
  final Color? baseColor;
  final bool useHighestOnHover;

  @override
  State<PixelGroupRow> createState() => _PixelGroupRowState();
}

class _PixelGroupRowState extends State<PixelGroupRow> {
  bool _hover = false;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final base = widget.baseColor ?? p.surfaceContainerHigh;
    final color = widget.useHighestOnHover && _hover ? p.surfaceContainerHighest : base;
    return MouseRegion(
      onEnter: widget.useHighestOnHover ? (_) => setState(() => _hover = true) : null,
      onExit: widget.useHighestOnHover ? (_) => setState(() => _hover = false) : null,
      child: TweenAnimationBuilder<Color?>(
        tween: ColorTween(end: color),
        duration: const Duration(milliseconds: 112),
        builder: (context, c, child) => Container(
          padding: widget.padding,
          decoration: BoxDecoration(color: context.look.glass ? c?.withValues(alpha: context.look.glassOpacity) : c, borderRadius: widget.position.radius),
          child: child,
        ),
        child: widget.child,
      ),
    );
  }
}

class PixelEmptyState extends StatelessWidget {
  const PixelEmptyState({super.key, required this.icon, required this.title, required this.message});

  final String icon;
  final String title;
  final String message;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Center(
      child: Padding(
        padding: const EdgeInsets.all(32),
        child: Column(mainAxisSize: MainAxisSize.min, children: [
          Container(
            width: 64,
            height: 64,
            decoration: BoxDecoration(shape: BoxShape.circle, color: p.surfaceContainerHigh),
            child: Center(child: PixelIcon(icon, size: 28, color: p.primaryContainer)),
          ),
          const SizedBox(height: 12),
          Text(title, style: PixelType.titleMedium.copyWith(color: p.onSurface)),
          const SizedBox(height: 12),
          ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 340),
            child: Text(message, textAlign: TextAlign.center, style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
          ),
        ]),
      ),
    );
  }
}

enum BannerTone { error, info, stale }

/// errorContainer warning / info / "Not live" banners (corner 18, continuous).
class PixelBanner extends StatelessWidget {
  const PixelBanner({super.key, required this.message, this.tone = BannerTone.info, this.action, this.onAction});

  final String message;
  final BannerTone tone;
  final String? action;
  final VoidCallback? onAction;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final (bg, fg, icon, iconColor) = switch (tone) {
      BannerTone.error => (p.errorContainer, p.onErrorContainer, 'warning', p.onErrorContainer),
      BannerTone.info => (p.surfaceContainerHigh, p.onSurface, 'info', p.primary),
      BannerTone.stale => (p.surfaceContainerHigh, p.onSurface, 'link_off', p.error),
    };
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 10),
      decoration: ShapeDecoration(color: bg, shape: squircle(18)),
      child: Row(children: [
        PixelIcon(icon, size: 18, filled: tone == BannerTone.error, color: iconColor),
        const SizedBox(width: 10),
        Expanded(child: Text(message, style: PixelType.bodyMedium.copyWith(color: fg))),
        if (action != null) ...[
          const SizedBox(width: 10),
          PixelPillButton(action!, role: PillRole.surface, height: 30, onPressed: onAction),
        ],
      ]),
    );
  }
}

enum ChipTone { positive, error, neutral }

/// Status chip: labelSmall in a capsule (padding 12/6).
class PixelStatusChip extends StatelessWidget {
  const PixelStatusChip(this.label, {super.key, this.tone = ChipTone.neutral, this.icon, this.padding = const EdgeInsets.symmetric(horizontal: 12, vertical: 6)});

  final String label;
  final ChipTone tone;
  final String? icon;
  final EdgeInsets padding;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final (bg, fg) = switch (tone) {
      ChipTone.positive => (p.primaryContainer, p.onPrimaryContainer),
      ChipTone.error => (p.errorContainer, p.onErrorContainer),
      ChipTone.neutral => (p.surfaceContainerLow, p.onSurfaceVariant),
    };
    return Container(
      padding: padding,
      decoration: ShapeDecoration(color: bg, shape: const StadiumBorder()),
      child: Row(mainAxisSize: MainAxisSize.min, children: [
        if (icon != null) ...[PixelIcon(icon!, size: 15, filled: true, color: fg), const SizedBox(width: 5)],
        Text(label, style: PixelType.labelSmall.copyWith(color: fg)),
      ]),
    );
  }
}

/// Round icon badge used by Settings/Alerts rows (circle in surfaceContainerLow).
class PixelCircularBadge extends StatelessWidget {
  const PixelCircularBadge(this.icon, {super.key, this.size = 40, this.iconSize = 19, this.highlighted = false, this.color, this.iconColor});

  final String icon;
  final double size;
  final double iconSize;
  final bool highlighted;
  final Color? color;
  final Color? iconColor;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Container(
      width: size,
      height: size,
      decoration: BoxDecoration(shape: BoxShape.circle, color: color ?? p.surfaceContainerLow),
      child: Center(
        child: PixelIcon(icon, size: iconSize, filled: highlighted, color: iconColor ?? (highlighted ? p.primary : p.onSurfaceVariant)),
      ),
    );
  }
}
