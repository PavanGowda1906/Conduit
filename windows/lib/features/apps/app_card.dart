// One app in the Apps grid (icon, name, version and package, Running / System badges, Open on phone, Force stop,
// Own window, Details) and the details dialog. Pure widgets: the page owns every call.

import 'dart:typed_data';

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../bridge/conduit_api.dart';
import '../../core/session_copy.dart';
import '../../design/look.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../../ui/pixel/buttons.dart';
import '../../ui/pixel/surfaces.dart';
import '../files/files_common.dart';

class AppCard extends StatelessWidget {
  const AppCard({super.key, required this.app, required this.icon, required this.onLaunch, required this.onStop, required this.onWindow, required this.onDetails, this.busy = false});

  final AppEntry app;
  final Uint8List? icon;
  final bool busy;
  final VoidCallback onLaunch;
  final VoidCallback onStop;
  final VoidCallback onWindow;
  final VoidCallback onDetails;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final running = app.isRunning == true;
    final sub = app.versionName == null || app.versionName!.isEmpty ? app.packageName : 'v${app.versionName} · ${app.packageName}';
    return Container(
      padding: const EdgeInsets.all(16),
      decoration: surfaceDecoration(context, base: p.surfaceContainerHigh, radius: 24),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              AppIcon(bytes: icon, size: 48),
              const SizedBox(width: 12),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      app.label,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: PixelType.titleMedium.copyWith(color: p.onSurface),
                    ),
                    const SizedBox(height: 2),
                    Text(
                      sub,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant),
                    ),
                    const SizedBox(height: 6),
                    // Fixed height, so cards without badges line up with the rest.
                    SizedBox(
                      height: 22,
                      child: Wrap(
                        spacing: 6,
                        clipBehavior: Clip.hardEdge,
                        children: [
                          if (running) const PixelStatusChip('Running', tone: ChipTone.positive, padding: EdgeInsets.symmetric(horizontal: 9, vertical: 3)),
                          if (app.isSystem == true) const PixelStatusChip('System', padding: EdgeInsets.symmetric(horizontal: 9, vertical: 3)),
                        ],
                      ),
                    ),
                  ],
                ),
              ),
            ],
          ),
          const SizedBox(height: 14),
          Row(
            children: [
              Expanded(
                child: PixelPillButton('Open on phone', icon: 'play_arrow', role: PillRole.primary, height: 34, fillWidth: true, enabled: !busy, onPressed: onLaunch),
              ),
              if (running) ...[const SizedBox(width: 6), PixelIconCircle('stop_circle', size: 34, tooltip: 'Force stop ${app.label}', onPressed: busy ? null : onStop)],
              const SizedBox(width: 6),
              PixelIconCircle('open_in_new', size: 34, tooltip: 'Open ${app.label} in its own window', onPressed: onWindow),
              const SizedBox(width: 6),
              PixelIconCircle('info', size: 34, tooltip: 'Details for ${app.label}', onPressed: onDetails),
            ],
          ),
        ],
      ),
    );
  }
}

/// 48×48 icon with a placeholder under it (and in place of it when the phone sends none).
class AppIcon extends StatelessWidget {
  const AppIcon({super.key, required this.bytes, this.size = 48});

  final Uint8List? bytes;
  final double size;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return ClipRSuperellipse(
      borderRadius: BorderRadius.circular(size * 0.28),
      child: SizedBox(
        width: size,
        height: size,
        child: Stack(
          fit: StackFit.expand,
          children: [
            ColoredBox(
              color: p.surfaceContainerLowest,
              child: Center(
                child: PixelIcon('apps', size: size / 2, filled: true, color: p.primary),
              ),
            ),
            if (bytes != null) Image.memory(bytes!, fit: BoxFit.cover, gaplessPlayback: true, filterQuality: FilterQuality.medium, errorBuilder: (_, _, _) => const SizedBox.shrink()),
          ],
        ),
      ),
    );
  }
}

enum AppDetailsAction { uninstall }

Future<AppDetailsAction?> showAppDetails(BuildContext context, {required AppEntry app, required AppDetails details, Uint8List? icon, String? uninstallBlock}) {
  final d = details;
  return showPixelDialog<AppDetailsAction>(
    context,
    title: d.label,
    width: 460,
    body: (ctx) {
      final p = ctx.palette;
      Widget row(String k, String v) => Padding(
        padding: const EdgeInsets.symmetric(vertical: 4),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            SizedBox(
              width: 120,
              child: Text(k, style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
            ),
            Expanded(
              child: Text(v, style: PixelType.bodyMedium.copyWith(color: p.onSurface)),
            ),
          ],
        ),
      );
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              AppIcon(bytes: icon, size: 40),
              const SizedBox(width: 12),
              Expanded(
                child: Text(d.packageName, style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
              ),
            ],
          ),
          const SizedBox(height: 10),
          if (d.versionName != null) row('Version', d.versionCode == null ? d.versionName! : '${d.versionName} (${d.versionCode})'),
          row('Installed from', d.installer ?? (app.isSystem == true ? 'Came with the phone' : 'Not known')),
          if (d.firstInstall != null) row('Installed', shortDate(d.firstInstall!)),
          if (d.lastUpdate != null) row('Updated', shortDate(d.lastUpdate!)),
          if (d.storageBytes != null) row('Storage', formatBytes(d.storageBytes)),
          if (d.permissionsSummary != null) row('Permissions', d.permissionsSummary!),
          if (uninstallBlock != null) ...[const SizedBox(height: 10), Text(uninstallBlock, style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant))],
        ],
      );
    },
    actions: (ctx) => [
      if (uninstallBlock == null) PixelPillButton('Uninstall…', icon: 'delete', role: PillRole.destructive, onPressed: () => Navigator.of(ctx).pop(AppDetailsAction.uninstall)),
      PixelPillButton('Close', role: PillRole.primary, onPressed: () => Navigator.of(ctx).pop()),
    ],
  );
}
