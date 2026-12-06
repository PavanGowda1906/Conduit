// One card of the Apps grid (AppsView.swift `appCard`): icon, Running/System pills, More menu circle,
// label, "v1.2 · com.pkg", Open in Window and Phone pills. Pure widget: no AppEnv access.

import 'package:flutter/widgets.dart';

import '../../../app_windows/app_window_controller.dart' show AppWindowPhase;
import '../../../src/rust/api/apps.dart' show PhoneApp;
import '../../../theme/pixel_icon.dart';
import '../../../theme/pixel_theme.dart';
import '../../../theme/typography.dart';
import '../../pixel/buttons.dart';
import '../../pixel/surfaces.dart';

class AppCard extends StatelessWidget {
  const AppCard({
    super.key,
    required this.app,
    required this.icon,
    required this.onMore,
    required this.onSecondaryTap,
    required this.onOpenOnPhone,
    this.running = false,
    this.canOpenInWindow = false,
    this.onOpenInWindow,
    this.windowPhase = AppWindowPhase.closed,
    this.canOpenOnPhone = true,
  });

  final PhoneApp app;
  final ImageProvider? icon;

  /// Called with the More circle's context, so the menu can anchor below it.
  final void Function(BuildContext anchor) onMore;

  /// Right-click anywhere on the card, with the pointer's global position.
  final void Function(Offset globalPosition) onSecondaryTap;
  final VoidCallback onOpenOnPhone;
  final bool running;
  final bool canOpenInWindow;
  final VoidCallback? onOpenInWindow;

  /// Open: the pill is Stop (it calls `onOpenInWindow` again); opening: a disabled Opening….
  final AppWindowPhase windowPhase;
  final bool canOpenOnPhone;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final subtitle = app.versionName.isEmpty ? app.package : 'v${app.versionName} · ${app.package}';
    return GestureDetector(
      behavior: HitTestBehavior.opaque,
      onSecondaryTapUp: (d) => onSecondaryTap(d.globalPosition),
      child: PixelCard(
        radius: 24,
        padding: 18,
        color: p.surfaceContainer,
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
            _AppIcon(icon: icon),
            const SizedBox(width: 12),
            // The pills shrink before they can push the More circle out (SwiftUI truncates the same way).
            Expanded(
              child: Row(mainAxisAlignment: MainAxisAlignment.end, children: [
                if (running)
                  Flexible(
                    child: Container(
                      padding: const EdgeInsets.symmetric(horizontal: 9, vertical: 4),
                      decoration: ShapeDecoration(color: p.surfaceContainerLowest, shape: const StadiumBorder()),
                      child: Row(mainAxisSize: MainAxisSize.min, children: [
                        Container(width: 7, height: 7, decoration: BoxDecoration(shape: BoxShape.circle, color: p.primaryContainer)),
                        const SizedBox(width: 5),
                        Flexible(
                          child: Text('Running', maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.labelSmall.copyWith(color: p.primary)),
                        ),
                      ]),
                    ),
                  ),
                if (running && app.isSystem) const SizedBox(width: 6),
                if (app.isSystem)
                  Flexible(
                    child: Container(
                      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
                      decoration: ShapeDecoration(color: p.surfaceContainerHighest, shape: const StadiumBorder()),
                      child: Text('System', maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
                    ),
                  ),
              ]),
            ),
            const SizedBox(width: 6),
            Builder(
              builder: (anchor) => PixelIconCircle(
                'more_vert',
                size: 30,
                iconSize: 18,
                color: p.surfaceContainerHigh,
                hoverColor: p.surfaceContainerHigh,
                iconColor: p.onSurface,
                tooltip: 'More actions for ${app.label}',
                onPressed: () => onMore(anchor),
              ),
            ),
          ]),
          const SizedBox(height: 16),
          Text(app.label, maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.titleMedium.copyWith(color: p.onSurface)),
          const SizedBox(height: 3),
          Text(subtitle, maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
          const SizedBox(height: 16),
          Row(children: [
            Expanded(
              child: switch (windowPhase) {
                AppWindowPhase.open => PixelPillButton('Stop', icon: 'close', role: PillRole.destructive, height: 34, fillWidth: true, onPressed: onOpenInWindow ?? () {}),
                AppWindowPhase.opening => PixelPillButton('Opening…', icon: 'desktop_windows', role: PillRole.primary, height: 34, fillWidth: true, enabled: false, onPressed: () {}),
                AppWindowPhase.closed => PixelPillButton(
                    'Open in Window',
                    icon: 'desktop_windows',
                    role: PillRole.primary,
                    height: 34,
                    fillWidth: true,
                    enabled: canOpenInWindow && onOpenInWindow != null,
                    onPressed: onOpenInWindow ?? () {},
                  ),
              },
            ),
            const SizedBox(width: 8),
            PixelPillButton('Phone', icon: 'smartphone', role: PillRole.surface, height: 34, enabled: canOpenOnPhone, onPressed: onOpenOnPhone),
          ]),
        ]),
      ),
    );
  }
}

/// 52×52 icon, corner 14 (continuous); placeholder surfaceContainerLowest + filled `apps` 24.
class _AppIcon extends StatelessWidget {
  const _AppIcon({required this.icon});

  final ImageProvider? icon;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final placeholder = DecoratedBox(
      decoration: ShapeDecoration(color: p.surfaceContainerLowest, shape: squircle(14)),
      child: Center(child: PixelIcon('apps', size: 24, filled: true, color: p.onSurfaceVariant)),
    );
    final img = icon;
    return SizedBox(
      width: 52,
      height: 52,
      child: img == null
          ? placeholder
          : ClipPath(
              clipper: ShapeBorderClipper(shape: squircle(14)),
              child: Image(
                image: img,
                width: 52,
                height: 52,
                fit: BoxFit.cover,
                filterQuality: FilterQuality.high,
                gaplessPlayback: true,
                errorBuilder: (_, _, _) => placeholder,
              ),
            ),
    );
  }
}
