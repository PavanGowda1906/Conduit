// A Flutter approximation of the native overlay card, drawn from the same OverlaySpec the host gets. Used by
// Settings > Alerts so the user (and design review) sees what pops up. The host draws the real one.

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../bridge/conduit_api.dart';
import '../../design/look.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../../ui/pixel/buttons.dart';

/// Native card width (logical px at 100 % scale).
const overlayCardWidth = 368.0;

String positionLabel(OverlayPosition p) => switch (p) {
      OverlayPosition.topRight => 'Top right',
      OverlayPosition.bottomRight => 'Bottom right',
      OverlayPosition.topCenter => 'Top centre',
    };

class OverlayPreview extends StatelessWidget {
  const OverlayPreview({super.key, required this.spec});

  final OverlaySpec spec;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final call = spec.variant == OverlayVariant.callPanel;
    final actions = spec.actions.where((a) => a.kind != OverlayActionKind.dismiss).toList();
    final dismiss = spec.actions.any((a) => a.kind == OverlayActionKind.dismiss);
    return ExcludeSemantics(
      child: Container(
        width: overlayCardWidth,
        padding: const EdgeInsets.fromLTRB(16, 14, 16, 14),
        decoration: surfaceDecoration(context, base: p.surfaceContainerHigh, radius: 24, outlined: true),
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, mainAxisSize: MainAxisSize.min, children: [
          Row(children: [
            PixelIcon(call ? 'call' : 'notifications_active', size: 16, filled: true, color: p.primary),
            const SizedBox(width: 6),
            Expanded(child: Text(spec.appLabel ?? 'Phone', maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.labelMedium.copyWith(fontWeight: FontWeight.w600, color: p.onSurfaceVariant))),
            if (dismiss) PixelIcon('close', size: 16, color: p.onSurfaceVariant),
          ]),
          const SizedBox(height: 6),
          if (spec.title != null) Text(spec.title!, maxLines: 2, overflow: TextOverflow.ellipsis, style: PixelType.labelLarge.copyWith(color: p.onSurface)),
          if (spec.body != null) Text(spec.body!, maxLines: 3, overflow: TextOverflow.ellipsis, style: PixelType.bodyMedium.copyWith(fontSize: 13, color: p.onSurfaceVariant)),
          if (actions.isNotEmpty) ...[
            const SizedBox(height: 10),
            Row(children: [
              for (final a in actions) ...[
                PixelPillButton(a.label, role: a.kind == OverlayActionKind.primary ? PillRole.primary : PillRole.surface, height: 30, onPressed: () {}),
                const SizedBox(width: 8),
              ],
            ]),
          ],
        ]),
      ),
    );
  }
}
