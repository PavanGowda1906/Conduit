// Home: battery, network and storage tiles from the telemetry LiveValue (snapshot + coalesced stream). Every
// field may be null (the phone did not report it): the tile says "Not reported" instead of guessing.

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../../core/session_copy.dart';
import '../../design/look.dart';
import '../../shell/page.dart';
import '../../theme/motion.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';

/// (icon, value, detail) for the battery tile.
(String, String, String) batteryText(Telemetry t) {
  final pct = t.batteryPercent;
  final icon = t.charging == true ? 'battery_charging_full' : (pct == null ? 'battery_std' : 'battery_${(pct.clamp(0, 100) * 6 / 100).round()}_bar');
  final detail = switch (t.charging) {
    true => 'Charging',
    false => 'On battery',
    null => pct == null ? 'Not reported' : 'Charging not reported',
  };
  return (icon == 'battery_6_bar' ? 'battery_full' : icon, pct == null ? '–' : '$pct%', detail);
}

(String, String, String) networkText(Telemetry t) {
  final (icon, value) = switch (t.network) {
    PhoneNetwork.wifi => ('wifi', 'Wi-Fi'),
    PhoneNetwork.cellular => ('signal_cellular_alt', 'Mobile data'),
    PhoneNetwork.ethernet => ('lan', 'Ethernet'),
    PhoneNetwork.none => ('wifi_off', 'No network'),
    PhoneNetwork.unknown => ('mobiledata_off', 'Unknown'),
    null => ('mobiledata_off', '–'),
  };
  final bars = t.signal;
  final detail = t.network == null ? 'Not reported' : (bars == null ? 'Signal not reported' : '${bars.clamp(0, 4)} of 4 bars');
  return (icon, value, detail);
}

(String, String, String, double?) storageText(Telemetry t) {
  final free = t.storageFreeBytes, total = t.storageTotalBytes;
  if (free == null) return ('storage', '–', 'Not reported', null);
  final used = total == null || total <= 0 ? null : (1 - free / total).clamp(0.0, 1.0);
  return ('storage', '${formatBytes(free)} free', total == null ? 'Total not reported' : 'of ${formatBytes(total)}', used);
}

class TelemetryTiles extends StatelessWidget {
  const TelemetryTiles({super.key});

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    return ListenableBuilder(
      listenable: env.telemetry,
      builder: (context, _) {
        final tv = env.telemetry;
        final t = tv.value;
        if (t == null && tv.error != null) return FailureState(failure: tv.error!, onRetry: tv.refresh);
        if (t == null) {
          return Semantics(
            label: 'Loading phone status',
            child: Row(children: [for (var i = 0; i < 3; i++) ...[if (i > 0) const SizedBox(width: 12), const Expanded(child: _Tile.skeleton())]]),
          );
        }
        final (bi, bv, bd) = batteryText(t);
        final (ni, nv, nd) = networkText(t);
        final (si, sv, sd, used) = storageText(t);
        return Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Expanded(child: _Tile(label: 'Battery', icon: bi, value: bv, detail: bd, highlight: t.charging == true)),
          const SizedBox(width: 12),
          Expanded(child: _Tile(label: 'Network', icon: ni, value: nv, detail: nd)),
          const SizedBox(width: 12),
          Expanded(child: _Tile(label: 'Storage', icon: si, value: sv, detail: sd, fraction: used)),
        ]);
      },
    );
  }
}

class _Tile extends StatelessWidget {
  const _Tile({required this.label, required this.icon, required this.value, required this.detail, this.highlight = false, this.fraction}) : skeleton = false;

  const _Tile.skeleton()
      : label = '',
        icon = '',
        value = '',
        detail = '',
        highlight = false,
        fraction = null,
        skeleton = true;

  final String label;
  final String icon;
  final String value;
  final String detail;
  final bool highlight;
  final double? fraction;
  final bool skeleton;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    Widget bar(double w, double h) => Container(width: w, height: h, decoration: ShapeDecoration(color: p.surfaceContainerHighest, shape: const StadiumBorder()));
    // At least 128 px; larger text (up to 200%) grows the tile instead of clipping it.
    return Container(
      constraints: const BoxConstraints(minHeight: 128),
      padding: const EdgeInsets.all(16),
      decoration: surfaceDecoration(context, base: p.surfaceContainerHigh, radius: 24),
      child: skeleton
          ? Column(crossAxisAlignment: CrossAxisAlignment.start, children: [bar(32, 32), const SizedBox(height: 18), bar(72, 18), const SizedBox(height: 8), bar(110, 12)])
          : Semantics(
              container: true,
              label: '$label: $value, $detail',
              excludeSemantics: true,
              child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                Row(children: [
                  PixelIcon(icon, size: 20, filled: true, color: highlight ? p.primary : p.onSurfaceVariant),
                  const SizedBox(width: 8),
                  Text(label, style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
                ]),
                const SizedBox(height: 14),
                Text(value, maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.numeric(22, weight: 600).copyWith(color: p.onSurface)),
                const SizedBox(height: 2),
                Text(detail, maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
                if (fraction != null) ...[
                  const SizedBox(height: 8),
                  LayoutBuilder(builder: (context, c) {
                    final spring = PixelMotion.defaultSpatial;
                    return Stack(children: [
                      Container(height: 6, decoration: ShapeDecoration(color: p.surfaceContainerLow, shape: const StadiumBorder())),
                      AnimatedContainer(
                        duration: spring.duration,
                        curve: spring.curve,
                        height: 6,
                        width: (c.maxWidth * fraction!).clamp(6.0, c.maxWidth),
                        decoration: ShapeDecoration(color: fraction! > 0.9 ? p.error : p.primaryContainer, shape: const StadiumBorder()),
                      ),
                    ]);
                  }),
                ],
              ]),
            ),
    );
  }
}
