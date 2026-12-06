// Port of the "WIRELESS SCRCPY" section of UI/SettingsView.swift: the switch with its status chip,
// Arm via USB / Disarm (adb usb), Idle Auto-Disarm, and the footnote.

import 'package:flutter/widgets.dart';
import 'package:material_ui/material_ui.dart' show Tooltip;

import '../../../app/env.dart';
import '../../../scrcpy/wireless_scrcpy_helpers.dart';
import '../../../theme/pixel_theme.dart';
import '../../../theme/typography.dart';
import '../../pixel/buttons.dart';
import '../../pixel/controls.dart';
import '../../pixel/surfaces.dart';

class WirelessScrcpySection extends StatelessWidget {
  const WirelessScrcpySection({super.key});

  @override
  Widget build(BuildContext context) {
    final env = AppEnv.of(context);
    final w = env.wirelessScrcpy;
    final p = context.palette;
    Widget titled(String title, String subtitle) => Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Text(title, style: PixelType.titleMedium.copyWith(color: p.onSurface)),
          const SizedBox(height: 2),
          Text(subtitle, style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
        ]);
    final serial = w.bridgeSerial;
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      Padding(
        padding: const EdgeInsets.only(left: 4, bottom: 10),
        child: Text('WIRELESS SCRCPY', style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
      ),
      PixelSegmentedGroup(children: [
        PixelGroupRow(
          position: SegmentPosition.first,
          child: Row(children: [
            PixelCircularBadge('wifi_tethering', highlighted: w.isReady),
            const SizedBox(width: 14),
            Expanded(child: titled('Wireless scrcpy', w.statusDetail)),
            const SizedBox(width: 14),
            PixelStatusChip(
              w.statusLabel,
              tone: w.statusIsPositive ? ChipTone.positive : (w.lastError != null ? ChipTone.error : ChipTone.neutral),
            ),
            const SizedBox(width: 14),
            PixelSwitch(value: w.isEnabled, enabled: w.canToggle, onChanged: w.setEnabled),
          ]),
        ),
        PixelGroupRow(
          position: SegmentPosition.middle,
          child: Row(children: [
            Tooltip(
              message: 'Moves adb to a random port in 49152–65535 and tells the phone to forward only to it. Needs the cable plugged in.',
              child: PixelPillButton(w.needsRearm ? 'Re-arm via USB' : 'Arm via USB', icon: 'usb', role: PillRole.primary, enabled: w.canArm, onPressed: w.arm),
            ),
            const SizedBox(width: 10),
            Tooltip(
              message: "Closes the phone's adb port. Works over Wi-Fi without the cable.",
              child: PixelPillButton('Disarm (adb usb)', icon: 'link_off', role: PillRole.tonal, enabled: w.canDisarm, onPressed: () => w.disarm()),
            ),
            const Spacer(),
            if (serial != null) ...[
              Text('adb', style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
              const SizedBox(width: 6),
              Text(serial, style: PixelType.numeric(12, weight: 600).copyWith(color: p.onSurface)),
            ],
          ]),
        ),
        PixelGroupRow(
          position: SegmentPosition.last,
          child: Row(children: [
            PixelCircularBadge('timer', highlighted: w.idleAutoDisarm != IdleAutoDisarm.off),
            const SizedBox(width: 14),
            Expanded(child: titled('Idle Auto-Disarm', 'Close the adb port after no scrcpy use. Re-arming needs the cable.')),
            const SizedBox(width: 14),
            PixelSegmentedButtons<IdleAutoDisarm>(
              options: IdleAutoDisarm.values,
              selected: w.idleAutoDisarm,
              fillWidth: false,
              height: 34,
              trackColor: p.surfaceContainerLow,
              label: (v) => v.label,
              onSelect: (v) => w.idleAutoDisarm = v,
            ),
          ]),
        ),
      ]),
      if (w.lastError != null)
        Padding(
          padding: const EdgeInsets.fromLTRB(4, 10, 4, 0),
          child: Text(w.lastError!, style: PixelType.labelMedium.copyWith(color: p.error)),
        )
      else if (w.notice != null)
        Padding(
          padding: const EdgeInsets.fromLTRB(4, 10, 4, 0),
          child: Text(w.notice!, style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
        ),
      Padding(
        padding: const EdgeInsets.fromLTRB(4, 10, 4, 0),
        child: Text(
          "All scrcpy traffic stays inside the encrypted Conduit tunnel. While armed, the phone's adb port is open on every network it joins until you disarm or it restarts; other devices can only ask the phone to approve them for USB debugging.",
          style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant),
        ),
      ),
    ]);
  }
}
