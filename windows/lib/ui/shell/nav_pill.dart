// Port of PixelFloatingNavPill.swift: nav capsule + companion status pill.

import 'package:flutter/widgets.dart';

import '../../app/env.dart';
import '../../src/rust/api/types.dart';
import '../../theme/motion.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../pixel/controls.dart';
import '../pixel/tactile.dart';

const double floatingNavClearance = 88;

enum Section {
  home('Home', 'home'),
  files('Files', 'folder'),
  apps('Apps', 'apps'),
  alerts('Alerts', 'notifications'),
  mirror('Mirror & Camera', 'photo_camera'),
  settings('Settings', 'settings');

  const Section(this.title, this.icon);
  final String title;
  final String icon;
}

/// Floating capsule: surfaceContainerHigh, two shadows, 1 px inner outlineVariant @0.28 stroke.
class FloatingCapsule extends StatelessWidget {
  const FloatingCapsule({super.key, required this.child, this.padding = const EdgeInsets.all(6)});

  final Widget child;
  final EdgeInsets padding;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Container(
      padding: padding,
      decoration: ShapeDecoration(
        color: p.surfaceContainerHigh,
        shape: StadiumBorder(side: BorderSide(color: p.outlineVariant.withValues(alpha: 0.28), width: 1, strokeAlign: BorderSide.strokeAlignInside)),
        shadows: [
          BoxShadow(color: Color.fromRGBO(0, 0, 0, p.isDark ? 0.36 : 0.14), blurRadius: 16, offset: const Offset(0, 6)),
          BoxShadow(color: Color.fromRGBO(0, 0, 0, p.isDark ? 0.20 : 0.06), blurRadius: 2, offset: const Offset(0, 1)),
        ],
      ),
      child: child,
    );
  }
}

class NavCapsule extends StatelessWidget {
  const NavCapsule({super.key, required this.selection, required this.alertCount, required this.onSelect, required this.shortcutLabel});

  final Section selection;
  final int alertCount;
  final ValueChanged<Section> onSelect;
  final String Function(Section) shortcutLabel;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final spring = PixelMotion.defaultSpatial;
    return FloatingCapsule(
      child: Row(mainAxisSize: MainAxisSize.min, children: [
        for (final s in Section.values) ...[
          if (s != Section.home) const SizedBox(width: 4),
          PixelTactile(
            onTap: () => onSelect(s),
            pressedScale: 0.94,
            tooltip: '${s.title} (${shortcutLabel(s)})',
            semanticLabel: s.title,
            builder: (context, hovered, _) {
              final selected = s == selection;
              Widget item = AnimatedContainer(
                duration: spring.duration,
                curve: spring.curve,
                height: 44,
                constraints: const BoxConstraints(minWidth: 44),
                padding: EdgeInsets.symmetric(horizontal: selected ? 16 : 12),
                decoration: ShapeDecoration(
                  color: selected ? p.primaryContainer : (hovered ? p.onSurface.withValues(alpha: 0.08) : const Color(0x00000000)),
                  shape: const StadiumBorder(),
                ),
                child: Row(mainAxisSize: MainAxisSize.min, children: [
                  PixelMorphIcon(s.icon, filled: selected, size: 20, color: selected ? p.onPrimaryContainer : p.onSurfaceVariant),
                  AnimatedSize(
                    duration: spring.duration,
                    curve: spring.curve,
                    alignment: Alignment.centerLeft,
                    child: selected
                        ? Padding(
                            padding: const EdgeInsets.only(left: 8),
                            child: Text(s.title, style: PixelType.labelLarge.copyWith(color: p.onPrimaryContainer)),
                          )
                        : const SizedBox.shrink(),
                  ),
                ]),
              );
              if (s == Section.alerts && alertCount > 0) {
                item = Stack(clipBehavior: Clip.none, children: [
                  item,
                  Positioned(
                    right: selected ? -4 : -2,
                    top: -2,
                    child: Container(
                      constraints: const BoxConstraints(minWidth: 18, minHeight: 18),
                      padding: const EdgeInsets.symmetric(horizontal: 5),
                      decoration: ShapeDecoration(
                        color: p.primary,
                        shape: StadiumBorder(side: BorderSide(color: p.surfaceContainerHigh, width: 1.5)),
                      ),
                      alignment: Alignment.center,
                      child: Text(alertCount > 99 ? '99+' : '$alertCount', style: PixelType.numeric(10, weight: 700).copyWith(color: p.onPrimary)),
                    ),
                  ),
                ]);
              }
              return item;
            },
          ),
        ],
      ]),
    );
  }
}

class CompanionStatusPill extends StatelessWidget {
  const CompanionStatusPill({super.key, required this.onTap});

  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final env = AppEnv.of(context);
    final t = env.tunnel;
    final p = context.palette;
    final active = t.isActive;
    final connecting = !active && t.state != TunnelState.disconnected;
    final (icon, label) = switch (t.route.kind) {
      RouteKind.usb => ('usb', 'USB'),
      RouteKind.wifi => ('wifi', 'Wi-Fi'),
      RouteKind.disconnected => ('link_off', connecting ? 'Connecting' : 'Offline'),
    };
    final battery = env.telemetry.battery;
    return PixelTactile(
      onTap: onTap,
      pressedScale: 0.94,
      semanticLabel: 'Connection: $label',
      builder: (context, hovered, _) => FloatingCapsule(
        padding: const EdgeInsets.only(left: 10, right: 16),
        child: Container(
          height: 54,
          decoration: ShapeDecoration(color: hovered ? p.onSurface.withValues(alpha: 0.06) : const Color(0x00000000), shape: const StadiumBorder()),
          child: Row(mainAxisSize: MainAxisSize.min, children: [
            SizedBox(
              width: 12,
              height: 12,
              child: Center(
                child: PixelPulseDot(
                  size: 8,
                  pulsing: connecting,
                  color: active ? p.primary : (connecting ? p.primaryContainer : p.outline),
                ),
              ),
            ),
            const SizedBox(width: 8),
            PixelIcon(icon, size: 16, filled: active, color: active ? p.primary : p.onSurfaceVariant),
            const SizedBox(width: 8),
            Text(label, style: PixelType.labelLarge.copyWith(color: p.onSurface)),
            if (active && battery != null) ...[
              const SizedBox(width: 8),
              Text('·', style: PixelType.labelLarge.copyWith(color: p.outline)),
              const SizedBox(width: 8),
              Text('${battery.levelPct}%', style: PixelType.numeric(13, weight: 600).copyWith(color: p.onSurface)),
            ],
          ]),
        ),
      ),
    );
  }
}
