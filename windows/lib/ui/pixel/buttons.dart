// Port of PixelPillButton, PixelFAB and the icon-circle buttons.

import 'package:flutter/widgets.dart';

import '../../theme/palette.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import 'tactile.dart';

enum PillRole { primary, tonal, surface, destructive }

(Color, Color, Color) pillColors(PixelPalette p, PillRole role) => switch (role) {
      PillRole.primary => (p.primaryContainer, p.primary, p.onPrimaryContainer),
      PillRole.tonal => (p.surfaceContainerHigh, p.surfaceContainerHighest, p.onSurface),
      PillRole.surface => (p.surfaceContainerLow, p.surfaceContainerHigh, p.onSurface),
      PillRole.destructive => (p.errorContainer, p.errorContainer.withValues(alpha: 0.9), p.onErrorContainer),
    };

class PixelPillButton extends StatelessWidget {
  const PixelPillButton(
    this.label, {
    super.key,
    this.icon,
    this.role = PillRole.tonal,
    this.height = 38,
    this.fillWidth = false,
    this.onPressed,
    this.enabled = true,
    this.tooltip,
  });

  final String label;
  final String? icon;
  final PillRole role;
  final double height;
  final bool fillWidth;
  final VoidCallback? onPressed;
  final bool enabled;
  final String? tooltip;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final (rest, hover, fg) = pillColors(p, role);
    return PixelTactile(
      onTap: onPressed,
      enabled: enabled && onPressed != null,
      semanticLabel: label,
      builder: (context, hovered, _) => AnimatedFill(
        color: hovered ? hover : rest,
        shape: const StadiumBorder(),
        padding: const EdgeInsets.symmetric(horizontal: 16),
        child: SizedBox(
          height: height,
          width: fillWidth ? double.infinity : null,
          child: Row(
            mainAxisSize: fillWidth ? MainAxisSize.max : MainAxisSize.min,
            mainAxisAlignment: MainAxisAlignment.center,
            children: [
              if (icon != null) ...[
                AnimatedSwitcher(
                  duration: const Duration(milliseconds: 180),
                  transitionBuilder: (c, a) => ScaleTransition(scale: Tween(begin: 0.5, end: 1.0).animate(a), child: FadeTransition(opacity: a, child: c)),
                  child: PixelIcon(icon!, key: ValueKey(icon), size: 16, weight: IconWeight.medium, filled: role == PillRole.primary, color: fg),
                ),
                const SizedBox(width: 7),
              ],
              Flexible(
                child: Text(label, maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.labelLarge.copyWith(color: fg)),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// Circular icon button (back, refresh, more, close...).
class PixelIconCircle extends StatelessWidget {
  const PixelIconCircle(
    this.icon, {
    super.key,
    this.size = 36,
    this.iconSize = 18,
    this.color,
    this.hoverColor,
    this.iconColor,
    this.onPressed,
    this.tooltip,
    this.filled = false,
    this.weight = IconWeight.medium,
  });

  final String icon;
  final double size;
  final double iconSize;
  final Color? color;
  final Color? hoverColor;
  final Color? iconColor;
  final VoidCallback? onPressed;
  final String? tooltip;
  final bool filled;
  final IconWeight weight;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return PixelTactile(
      onTap: onPressed,
      focusShape: FocusShape.circle,
      pressedScale: 0.94,
      semanticLabel: tooltip ?? icon,
      builder: (context, hovered, _) => AnimatedFill(
        color: hovered ? (hoverColor ?? p.surfaceContainerHighest) : (color ?? p.surfaceContainer),
        shape: const CircleBorder(),
        child: SizedBox(
          width: size,
          height: size,
          child: Center(child: PixelIcon(icon, size: iconSize, filled: filled, weight: weight, color: iconColor ?? p.onSurface)),
        ),
      ),
    );
  }
}

class PixelFab extends StatelessWidget {
  const PixelFab({super.key, required this.icon, this.title, this.tonal = false, this.onPressed});

  final String icon;
  final String? title;
  final bool tonal;
  final VoidCallback? onPressed;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final fg = tonal ? p.onSurface : p.onPrimaryContainer;
    return PixelTactile(
      onTap: onPressed,
      pressedScale: 0.96,
      focusShape: FocusShape.rounded,
      focusRadius: 16,
      semanticLabel: title ?? icon,
      builder: (context, hovered, _) => AnimatedFill(
        color: tonal
            ? (hovered ? p.surfaceContainerHighest : p.surfaceContainerHigh)
            : (hovered ? p.primary : p.primaryContainer),
        shape: RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(16)),
        padding: EdgeInsets.symmetric(horizontal: title == null ? 0 : 20),
        child: ConstrainedBox(
          constraints: const BoxConstraints(minWidth: 56, minHeight: 56),
          child: Row(mainAxisSize: MainAxisSize.min, mainAxisAlignment: MainAxisAlignment.center, children: [
            PixelIcon(icon, size: 22, weight: IconWeight.medium, filled: !tonal, color: fg),
            if (title != null) ...[const SizedBox(width: 10), Text(title!, style: PixelType.labelLarge.copyWith(color: fg))],
          ]),
        ),
      ),
    );
  }
}
