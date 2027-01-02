// Port of UI/SettingsView.swift + ThemeStudioCard.swift (docs/mac-design-spec.md "Settings").

import 'package:flutter/widgets.dart';
import 'package:material_ui/material_ui.dart' show showDialog, Dialog;

import '../../app/env.dart';
import '../../src/rust/api/client.dart' as client;
import '../../src/rust/api/pairing.dart' as pairing;
import '../../src/rust/api/system.dart' as sys;
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../dialogs/pair_dialog.dart';
import '../pixel/buttons.dart';
import '../pixel/controls.dart';
import '../pixel/surfaces.dart';
import '../shell/nav_pill.dart';
import 'settings/keyboard_shortcuts_section.dart';
import 'settings/theme_studio.dart';
import 'settings/wireless_scrcpy_section.dart';

class SettingsScreen extends StatelessWidget {
  const SettingsScreen({super.key});

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return SingleChildScrollView(
      padding: const EdgeInsets.fromLTRB(28, 20, 28, floatingNavClearance),
      child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
        Text('Settings', style: PixelType.headlineMedium.copyWith(color: p.onSurface)),
        const SizedBox(height: 4),
        Text('Pairing & wireless, wallpaper & style, phone permissions, continuity toggles & local tools',
            style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
        const SizedBox(height: 24),
        const _PairingSection(),
        ...const [SizedBox(height: 24), WirelessScrcpySection()],
        const SizedBox(height: 24),
        const ThemeStudioCard(),
        const SizedBox(height: 24),
        const _PermissionsSection(),
        const SizedBox(height: 24),
        const _PreferencesSection(),
        const SizedBox(height: 24),
        const _PcModeSection(),
        ...const [SizedBox(height: 24), KeyboardShortcutsSection()],
        const SizedBox(height: 24),
        const _LocalToolsSection(),
        const SizedBox(height: 24),
        const _AboutCard(),
      ]),
    );
  }
}

class _SectionLabel extends StatelessWidget {
  const _SectionLabel(this.text, {this.trailing});

  final String text;
  final Widget? trailing;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Padding(
      padding: const EdgeInsets.only(left: 4, bottom: 10),
      child: Row(children: [
        Text(text.toUpperCase(), style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
        const Spacer(),
        ?trailing,
      ]),
    );
  }
}

/// Standard row: badge, title + subtitle, trailing control.
class _SettingRow extends StatelessWidget {
  const _SettingRow({required this.icon, required this.title, required this.subtitle, this.trailing, this.highlighted = false});

  final String icon;
  final String title;
  final String subtitle;
  final Widget? trailing;
  final bool highlighted;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Row(children: [
      PixelCircularBadge(icon, highlighted: highlighted),
      const SizedBox(width: 14),
      Expanded(
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Text(title, style: PixelType.titleMedium.copyWith(color: p.onSurface)),
          Text(subtitle, style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
        ]),
      ),
      if (trailing != null) ...[const SizedBox(width: 14), trailing!],
    ]);
  }
}

class _PairingSection extends StatelessWidget {
  const _PairingSection();

  Future<void> _confirmUnpair(BuildContext context) async {
    final env = AppEnv.read(context);
    final p = context.palette;
    final name = env.tunnel.paired?.deviceName ?? 'phone';
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => Dialog(
        backgroundColor: p.surfaceContainerHigh,
        shape: RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(28)),
        child: SizedBox(
          width: 400,
          child: Padding(
            padding: const EdgeInsets.all(24),
            child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
              Text('Unpair $name?', style: PixelType.titleLarge.copyWith(color: p.onSurface)),
              const SizedBox(height: 8),
              Text('Removes the stored session key from Credential Manager and disconnects the tunnel.',
                  style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
              const SizedBox(height: 20),
              Row(mainAxisAlignment: MainAxisAlignment.end, children: [
                PixelPillButton('Cancel', role: PillRole.tonal, onPressed: () => Navigator.of(ctx).pop(false)),
                const SizedBox(width: 10),
                PixelPillButton('Unpair', icon: 'link_off', role: PillRole.destructive, onPressed: () => Navigator.of(ctx).pop(true)),
              ]),
            ]),
          ),
        ),
      ),
    );
    if (ok == true) await env.tunnel.unpair();
  }

  @override
  Widget build(BuildContext context) {
    final env = AppEnv.of(context);
    final t = env.tunnel;
    final p = context.palette;
    final paired = t.paired;
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      const _SectionLabel('Device pairing & wireless'),
      PixelSegmentedGroup(children: [
        PixelGroupRow(
          position: SegmentPosition.first,
          child: Row(children: [
            PixelCircularBadge('smartphone', highlighted: paired != null),
            const SizedBox(width: 14),
            Expanded(
              child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                Text(paired?.deviceName ?? 'No phone paired', style: PixelType.titleMedium.copyWith(color: p.onSurface)),
                if (paired != null) ...[
                  Text('Peer ${paired.peerShort}', style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
                  Text('Last LAN ${paired.lastLanHost ?? 'None yet'}', style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
                ] else
                  Text('Pair via QR to connect over encrypted Wi-Fi or USB', style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
              ]),
            ),
            PixelStatusChip(
              t.isActive ? 'Connected · ${t.routeLabel}' : (paired != null ? 'Paired' : 'Not paired'),
              tone: t.isActive ? ChipTone.positive : ChipTone.neutral,
            ),
          ]),
        ),
        PixelGroupRow(
          position: SegmentPosition.middle,
          child: _SettingRow(
            icon: 'sync_alt',
            title: 'Connection Mode',
            subtitle: switch (t.transportMode) {
              sys.TransportMode.auto => 'USB when plugged in, otherwise encrypted Wi-Fi',
              sys.TransportMode.usbOnly => 'Only connect through adb forward over USB',
              sys.TransportMode.wifiOnly => 'Only connect over the encrypted local network',
            },
            trailing: SizedBox(
              width: 300,
              child: PixelSegmentedButtons<sys.TransportMode>(
                options: sys.TransportMode.values,
                selected: t.transportMode,
                height: 34,
                trackColor: p.surfaceContainerLow,
                label: (m) => switch (m) {
                  sys.TransportMode.auto => 'Auto',
                  sys.TransportMode.usbOnly => 'USB Only',
                  sys.TransportMode.wifiOnly => 'Wi-Fi Only',
                },
                onSelect: t.setTransportMode,
              ),
            ),
          ),
        ),
        if (t.problemText != null && !t.isActive)
          PixelGroupRow(
            position: SegmentPosition.middle,
            baseColor: p.errorContainer,
            child: Row(children: [
              PixelIcon('warning', size: 18, filled: true, color: p.onErrorContainer),
              const SizedBox(width: 10),
              Expanded(child: Text(t.problemText!, style: PixelType.bodyMedium.copyWith(color: p.onErrorContainer))),
            ]),
          ),
        PixelGroupRow(
          position: SegmentPosition.last,
          child: Wrap(spacing: 10, runSpacing: 10, children: [
            PixelPillButton('Pair via QR', icon: 'qr_code_2', role: PillRole.primary, onPressed: () => showPairDialog(context)),
            PixelPillButton(paired != null ? 'Rotate via Code' : 'Pair via Code', icon: 'key', role: PillRole.tonal,
                onPressed: () => showPairDialog(context, code: true)),
            if (paired != null) PixelPillButton('Unpair', icon: 'link_off', role: PillRole.destructive, onPressed: () => _confirmUnpair(context)),
          ]),
        ),
      ]),
    ]);
  }
}

class _PermissionsSection extends StatelessWidget {
  const _PermissionsSection();

  @override
  Widget build(BuildContext context) {
    final env = AppEnv.of(context);
    final perms = env.notifications.permissions;
    final active = env.tunnel.isActive;
    Widget chip(bool? granted) => granted == null
        ? PixelStatusChip(active ? '—' : 'Phone not connected')
        : PixelStatusChip(granted ? 'Granted' : 'Not Granted', icon: granted ? 'check_circle' : 'warning', tone: granted ? ChipTone.positive : ChipTone.error);
    final call = env.telemetry.call;
    final callStatus = !active
        ? 'Phone not connected'
        : call == null
            ? 'Waiting for telemetry…'
            : !call.supported
                ? 'Unsupported'
                : !call.permissionGranted
                    ? 'Permission Missing'
                    : !call.enabled
                        ? 'Disabled on Phone'
                        : (call.canControl ? 'Enabled (Full Control)' : 'Enabled (Read Only)');
    final rows = <(String, String, String, bool?)>[
      ('notifications', 'Notification Access', 'Read posted alerts and verification codes from phone', perms?.notificationListenerGranted),
      ('hub', 'Notification Listener Bound', 'Android listener service actively bound to Conduit', perms?.notificationListenerBound),
      ('notifications_active', 'Post Notifications', 'Show local companion foreground service status', perms?.postNotificationsGranted),
      ('folder_open', 'All Files Access', 'Browse, upload, and download shared storage', perms?.allFilesAccess),
    ];
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      _SectionLabel('Phone permissions',
          trailing: PixelPillButton('Refresh', icon: 'refresh', role: PillRole.tonal, height: 32, enabled: active, onPressed: env.notifications.refreshPermissions)),
      PixelSegmentedGroup(children: [
        for (var i = 0; i < rows.length; i++)
          PixelGroupRow(
            position: SegmentPosition.of(i, rows.length + 1),
            child: _SettingRow(icon: rows[i].$1, title: rows[i].$2, subtitle: rows[i].$3, highlighted: rows[i].$4 == true, trailing: chip(rows[i].$4)),
          ),
        PixelGroupRow(
          position: SegmentPosition.last,
          child: _SettingRow(
            icon: 'call',
            title: 'Call Awareness',
            subtitle: 'Detect incoming/active calls and answer or end from PC',
            highlighted: call?.enabled == true,
            trailing: PixelStatusChip(callStatus, tone: call?.enabled == true ? ChipTone.positive : ChipTone.neutral),
          ),
        ),
      ]),
    ]);
  }
}

class _PreferencesSection extends StatelessWidget {
  const _PreferencesSection();

  @override
  Widget build(BuildContext context) {
    final env = AppEnv.of(context);
    final s = env.settings;
    final rows = <(String, String, String, bool, ValueChanged<bool>)>[
      ('content_paste', 'Auto-Sync Clipboard', 'Duplex sync between PC and phone while connected', s.clipboardAutoSync, env.clipboard.setAutoSync),
      ('flip_to_front', 'Floating Alerts', 'Show non-activating Pixel toast panels for incoming alerts', s.floatingAlertsEnabled, env.notifications.setFloatingAlerts),
      ('visibility_off', 'Hide Sensitive Apps', 'Redact banking, wallet, authenticator, and password-manager alerts', s.hideSensitiveApps, env.notifications.setHideSensitive),
      ('screenshot', 'Screenshot Handoff', 'Show floating preview panel immediately when you capture on phone', s.screenshotHandoffEnabled, (v) => s.screenshotHandoffEnabled = v),
      ('content_copy', 'Auto-Copy Screenshots', 'Automatically copy full-resolution phone screenshots to PC clipboard', s.screenshotAutoCopyEnabled, (v) => s.screenshotAutoCopyEnabled = v),
    ];
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      const _SectionLabel('Preferences'),
      PixelSegmentedGroup(children: [
        for (var i = 0; i < rows.length; i++)
          PixelGroupRow(
            position: SegmentPosition.of(i, rows.length),
            child: _SettingRow(icon: rows[i].$1, title: rows[i].$2, subtitle: rows[i].$3, highlighted: rows[i].$4, trailing: PixelSwitch(value: rows[i].$4, onChanged: rows[i].$5)),
          ),
      ]),
    ]);
  }
}

class _PcModeSection extends StatelessWidget {
  const _PcModeSection();

  @override
  Widget build(BuildContext context) {
    final env = AppEnv.of(context);
    final s = env.settings;
    final p = context.palette;
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      const _SectionLabel('PC Mode'),
      PixelSegmentedGroup(children: [
        PixelGroupRow(
          position: SegmentPosition.first,
          child: _SettingRow(
            icon: 'smartphone',
            title: 'Move Apps to Phone When PC Mode Closes',
            subtitle: 'Open PC Mode apps continue on the phone screen',
            highlighted: s.pcModeMoveAppsToPhone,
            trailing: PixelSwitch(value: s.pcModeMoveAppsToPhone, onChanged: (v) => s.pcModeMoveAppsToPhone = v),
          ),
        ),
        PixelGroupRow(
          position: SegmentPosition.last,
          child: _SettingRow(
            icon: 'mouse',
            title: 'Right-Click',
            subtitle: 'Opens app context menus (Brave, Firefox). Shift-click for Back. Applies from the next PC Mode start.',
            trailing: SizedBox(
              width: 240,
              child: PixelSegmentedButtons<String>(
                options: const ['contextMenu', 'back'],
                selected: s.pcModeRightClick,
                height: 34,
                trackColor: p.surfaceContainerLow,
                label: (v) => v == 'back' ? 'Back' : 'Context Menu',
                onSelect: (v) => s.pcModeRightClick = v,
              ),
            ),
          ),
        ),
      ]),
    ]);
  }
}

class _LocalToolsSection extends StatelessWidget {
  const _LocalToolsSection();

  @override
  Widget build(BuildContext context) {
    final adb = pairing.locatedAdb();
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      const _SectionLabel('Local tools'),
      PixelSegmentedGroup(children: [
        PixelGroupRow(
          position: SegmentPosition.single,
          child: _SettingRow(
            icon: 'terminal',
            title: 'adb',
            subtitle: adb ?? 'Not found (install Android platform-tools, or put adb.exe in platform-tools next to Conduit)',
            highlighted: adb != null,
          ),
        ),
      ]),
    ]);
  }
}

class _AboutCard extends StatelessWidget {
  const _AboutCard();

  @override
  Widget build(BuildContext context) {
    final env = AppEnv.of(context);
    final p = context.palette;
    final cells = <(String, String)>[
      ('APPLICATION', 'Conduit for Windows'),
      ('VERSION', client.bridgeVersion()),
      ('TRANSPORT', 'USB loopback · encrypted LAN (v3 PFS)'),
      ('CONNECTED PEER', env.tunnel.isActive ? (env.tunnel.peerDescription ?? 'Connected') : 'Not connected'),
    ];
    return PixelCard(
      radius: 28,
      padding: 22,
      child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
        Row(children: [
          Container(
            width: 48,
            height: 48,
            decoration: BoxDecoration(shape: BoxShape.circle, color: p.primaryContainer),
            child: Center(child: PixelIcon('smartphone', size: 24, filled: true, color: p.onPrimaryContainer)),
          ),
          const SizedBox(width: 14),
          Expanded(child: Text('About Conduit', style: PixelType.titleLarge.copyWith(color: p.onSurface))),
          const PixelStatusChip('Local Only', tone: ChipTone.positive),
        ]),
        const SizedBox(height: 16),
        LayoutBuilder(builder: (context, c) {
          final cols = (c.maxWidth / 212).floor().clamp(1, 4);
          final w = (c.maxWidth - 12 * (cols - 1)) / cols;
          return Wrap(spacing: 12, runSpacing: 12, children: [
            for (final (label, value) in cells)
              Container(
                width: w,
                padding: const EdgeInsets.all(14),
                decoration: ShapeDecoration(color: p.surfaceContainerLow, shape: squircle(16)),
                child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                  Text(label, style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
                  const SizedBox(height: 4),
                  Text(value, style: PixelType.titleMedium.copyWith(color: p.onSurface)),
                ]),
              ),
          ]);
        }),
      ]),
    );
  }
}
