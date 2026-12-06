// Port of UI/HomeView.swift (layout, copy and metrics from docs/mac-design-spec.md "Home").

import 'dart:async';
import 'dart:ui' show ImageFilter;

import 'package:file_selector/file_selector.dart';
import 'package:flutter/widgets.dart';
import 'package:material_ui/material_ui.dart' show showDialog, Dialog, TextField, InputDecoration, InputBorder;

import '../../app/env.dart';
import '../../app/files_store.dart';
import '../../src/rust/api/device.dart' as dev;
import '../../src/rust/api/notifications.dart' as rn;
import '../../src/rust/api/types.dart';
import '../../theme/motion.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../dialogs/pair_dialog.dart';
import '../pixel/buttons.dart';
import '../pixel/controls.dart';
import '../pixel/squiggly.dart';
import '../pixel/surfaces.dart';
import '../shell/nav_pill.dart';
import '../shell/workspace.dart';

class HomeScreen extends StatelessWidget {
  const HomeScreen({super.key});

  @override
  Widget build(BuildContext context) {
    final env = AppEnv.of(context);
    return LayoutBuilder(builder: (context, c) {
      final wide = c.maxWidth - 56 >= 820;
      final rightWidth = ((c.maxWidth - 56) * 0.40).clamp(320.0, 420.0);
      final left = Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: const [
        _QuickControls(),
        SizedBox(height: 20),
        _ScreenshotClipboardGroup(),
        SizedBox(height: 20),
        _StorageCard(),
      ]);
      final right = Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: const [
        _MediaCard(),
        SizedBox(height: 20),
        _RecentAlerts(),
      ]);
      return SingleChildScrollView(
        padding: const EdgeInsets.fromLTRB(28, 20, 28, floatingNavClearance),
        child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          const _TopBar(),
          const SizedBox(height: 22),
          const _Hero(),
          if (env.tunnel.problemText != null && !env.tunnel.isActive) ...[
            const SizedBox(height: 22),
            PixelBanner(
              message: env.tunnel.problemText!,
              tone: BannerTone.error,
              action: 'Open Settings',
              onAction: () => WorkspaceNav.of(context)(Section.settings),
            ),
          ],
          if (env.telemetry.call != null && env.telemetry.call!.phase != dev.CallPhase.idle) ...[
            const SizedBox(height: 22),
            const _CallCard(),
          ],
          const SizedBox(height: 22),
          if (wide)
            Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
              Expanded(child: left),
              const SizedBox(width: 22),
              SizedBox(width: rightWidth, child: right),
            ])
          else ...[
            left,
            const SizedBox(height: 22),
            right,
          ],
        ]),
      );
    });
  }
}

class _TopBar extends StatelessWidget {
  const _TopBar();

  @override
  Widget build(BuildContext context) {
    final env = AppEnv.of(context);
    final t = env.tunnel;
    final p = context.palette;
    final status = t.isActive ? 'Connected · ${t.routeLabel}' : t.stateLabel;
    return Row(children: [
      Text('Conduit', style: PixelType.titleMedium.copyWith(color: p.onSurface)),
      const SizedBox(width: 12),
      Expanded(
        child: Align(
          alignment: Alignment.centerLeft,
          child: Container(
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 5),
            decoration: ShapeDecoration(color: p.surfaceContainerHigh, shape: const StadiumBorder()),
            child: Row(mainAxisSize: MainAxisSize.min, children: [
              Container(width: 7, height: 7, decoration: BoxDecoration(shape: BoxShape.circle, color: t.isActive ? p.primaryContainer : p.outline)),
              const SizedBox(width: 6),
              Flexible(child: Text(status, maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant))),
            ]),
          ),
        ),
      ),
      const SizedBox(width: 12),
      if (!t.isActive) ...[
        PixelPillButton(
          'Pair via QR',
          icon: 'qr_code_2',
          role: t.isPaired ? PillRole.tonal : PillRole.primary,
          height: 36,
          tooltip: 'Show a QR code to pair your phone over encrypted Wi-Fi',
          onPressed: () => showPairDialog(context),
        ),
        const SizedBox(width: 12),
      ],
      PixelPillButton(
        t.state == TunnelState.disconnected ? 'Connect' : 'Disconnect',
        icon: t.state == TunnelState.disconnected ? 'link' : 'link_off',
        role: t.state == TunnelState.disconnected && t.isPaired ? PillRole.primary : PillRole.tonal,
        height: 36,
        enabled: t.isPaired,
        onPressed: t.toggleConnection,
      ),
    ]);
  }
}

class _Hero extends StatelessWidget {
  const _Hero();

  @override
  Widget build(BuildContext context) {
    final env = AppEnv.of(context);
    final t = env.tunnel;
    final p = context.palette;
    final active = t.isActive;
    final heroStatus = switch (t.state) {
      TunnelState.active => 'Connected',
      TunnelState.disconnected => t.paired != null
          ? 'Paired with ${t.paired!.deviceName} · Connect over encrypted Wi-Fi or USB'
          : 'Pair via QR to connect over encrypted Wi-Fi or USB',
      TunnelState.ensuringForward => 'Setting up ADB…',
      TunnelState.startingService => 'Starting service…',
      _ => t.stateLabel,
    };
    final bat = env.telemetry.battery;
    return Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
      Text(t.phone?.model ?? 'No Device Connected',
          maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.displaySmall.copyWith(color: p.onSurface)),
      const SizedBox(height: 6),
      Wrap(crossAxisAlignment: WrapCrossAlignment.center, spacing: 10, runSpacing: 6, children: [
        Container(width: 8, height: 8, decoration: BoxDecoration(shape: BoxShape.circle, color: active ? p.primaryContainer : p.outline)),
        Text(active && t.peerDescription != null ? t.peerDescription! : heroStatus,
            style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
        if (t.route.kind != RouteKind.disconnected)
          Container(
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 4),
            decoration: ShapeDecoration(color: p.primaryContainer, shape: const StadiumBorder()),
            child: Row(mainAxisSize: MainAxisSize.min, children: [
              PixelIcon(t.route.kind == RouteKind.usb ? 'usb' : 'wifi', size: 14, filled: true, color: p.onPrimaryContainer),
              const SizedBox(width: 5),
              Text(t.routeLabel, style: PixelType.numeric(12, weight: 600).copyWith(color: p.onPrimaryContainer)),
            ]),
          ),
        if (bat != null && active) ...[
          Text('·', style: TextStyle(color: p.outline)),
          Row(mainAxisSize: MainAxisSize.min, children: [
            PixelIcon(bat.isCharging ? 'battery_charging_full' : 'battery_full', size: 15, filled: true, color: p.primary),
            const SizedBox(width: 4),
            Text('${bat.levelPct}%', style: PixelType.numeric(13).copyWith(color: p.onSurface)),
            if (env.telemetry.chargeLabel != null) ...[
              const SizedBox(width: 4),
              Text('(${env.telemetry.chargeLabel})', style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
            ],
            const SizedBox(width: 4),
            Text('· ${(bat.tempTenthsC / 10).toStringAsFixed(1)} °C', style: PixelType.numeric(12, weight: 400).copyWith(color: p.onSurfaceVariant)),
          ]),
        ],
      ]),
    ]);
  }
}

class _CallCard extends StatelessWidget {
  const _CallCard();

  @override
  Widget build(BuildContext context) {
    final env = AppEnv.of(context);
    final call = env.telemetry.call!;
    final p = context.palette;
    final title = call.phase == dev.CallPhase.ringing ? (call.isIncoming ? 'Incoming Call' : 'Outgoing Call') : 'Active Call';
    return PixelCard(
      radius: 24,
      padding: 18,
      child: Row(children: [
        Container(
          width: 44,
          height: 44,
          decoration: BoxDecoration(shape: BoxShape.circle, color: p.primaryContainer),
          child: Center(child: PixelIcon(call.phase == dev.CallPhase.ringing ? 'call' : 'phone_in_talk', size: 22, filled: true, color: p.onPrimaryContainer)),
        ),
        const SizedBox(width: 14),
        Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text(title, style: PixelType.titleMedium.copyWith(color: p.onSurface)),
            Text(call.canControl ? 'Call controls ready on PC' : 'Read-only call awareness', style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
          ]),
        ),
        if (call.canControl) ...[
          if (call.phase == dev.CallPhase.ringing && call.isIncoming) ...[
            PixelPillButton('Answer', icon: 'call', role: PillRole.primary, height: 36, onPressed: env.telemetry.answerCall),
            const SizedBox(width: 10),
          ],
          PixelPillButton('End', icon: 'call_end', role: PillRole.destructive, height: 36, onPressed: env.telemetry.endCall),
        ],
      ]),
    );
  }
}

class _QuickControls extends StatelessWidget {
  const _QuickControls();

  @override
  Widget build(BuildContext context) {
    final env = AppEnv.of(context);
    final p = context.palette;
    final active = env.tunnel.isActive;
    final usb = env.tunnel.route.kind == RouteKind.usb;
    final streamRoute = env.streamRoute.subtitle;
    final clip = env.clipboard;
    final ringing = env.telemetry.isRingingPhone;
    final pcMode = env.pc.pcMode;
    final tiles = <Widget>[
      PixelQuickTile(
        title: 'Mount in Explorer',
        subtitle: active ? 'Ready to mount' : 'Connect phone',
        icon: 'folder_shared',
        active: false,
        enabled: active,
        onTap: () => WorkspaceNav.of(context)(Section.files),
      ),
      PixelQuickTile(
        title: 'Auto-Sync Clipboard',
        subtitle: clip.statusLine.isNotEmpty ? clip.statusLine : (clip.autoSync ? 'Duplex sync active' : 'Paused'),
        icon: 'content_paste',
        active: clip.autoSync,
        onTap: () => clip.setAutoSync(!clip.autoSync),
      ),
      PixelQuickTile(
        title: 'Mirror Screen',
        subtitle: env.isMirroring ? '$streamRoute · live' : streamRoute,
        icon: 'screen_share',
        active: env.isMirroring,
        // Toggles like the Mac tile; with no usable route it opens Mirror & Camera, which says why.
        onTap: () => env.isMirroring || env.streamRoute.isScrcpy ? env.toggleMirror() : WorkspaceNav.of(context)(Section.mirror),
      ),
      PixelQuickTile(
        title: 'PC Mode',
        subtitle: pcMode.isActive ? (pcMode.statusLine ?? 'Virtual display active') : (usb ? 'USB · desktop window' : 'Arm Wireless scrcpy, or connect a cable'),
        icon: 'desktop_windows',
        active: pcMode.isActive,
        // Toggles like the Mac tile; with no usable route it opens Mirror & Camera, which says why.
        onTap: () => pcMode.isActive || env.streamRoute.isScrcpy ? env.pc.togglePcMode() : WorkspaceNav.of(context)(Section.mirror),
      ),
      PixelQuickTile(
        title: 'Phone Camera',
        subtitle: env.camera.isRunning ? (env.camera.statusLine.isNotEmpty ? env.camera.statusLine : 'Webcam active') : streamRoute,
        icon: 'photo_camera',
        active: env.isCameraRunning,
        onTap: () => env.isCameraRunning || env.streamRoute.isScrcpy ? env.toggleCamera() : WorkspaceNav.of(context)(Section.mirror),
      ),
      PixelQuickTile(
        title: ringing ? 'Ringing Phone' : 'Ring Phone',
        subtitle: ringing ? 'Tap to silence' : 'Play alarm tone',
        icon: 'ring_volume',
        active: ringing,
        enabled: active,
        onTap: env.telemetry.toggleRing,
      ),
      PixelQuickTile(
        title: 'Send to Phone',
        subtitle: active ? 'Link or file' : 'Connect to send',
        icon: 'upload_file',
        active: false,
        enabled: active,
        onTap: () => showSendToPhone(context),
      ),
    ];
    final activeCount = [clip.autoSync, ringing, pcMode.isActive].where((b) => b).length;
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      Row(children: [
        Text('Quick Controls', style: PixelType.titleMedium.copyWith(color: p.onSurface)),
        const Spacer(),
        Text(activeCount > 0 ? '$activeCount active' : '6 controls', style: PixelType.numeric(12).copyWith(color: p.onSurfaceVariant)),
      ]),
      const SizedBox(height: 12),
      LayoutBuilder(builder: (context, c) {
        final w = (c.maxWidth - 12) / 2;
        return Wrap(spacing: 12, runSpacing: 12, children: [for (final t in tiles) SizedBox(width: w, child: t)]);
      }),
    ]);
  }
}

class _ScreenshotClipboardGroup extends StatelessWidget {
  const _ScreenshotClipboardGroup();

  @override
  Widget build(BuildContext context) {
    final env = AppEnv.of(context);
    final p = context.palette;
    final s = env.settings;
    final on = s.screenshotHandoffEnabled;
    return PixelSegmentedGroup(children: [
      PixelGroupRow(
        position: SegmentPosition.first,
        child: Row(children: [
          Container(
            width: 38,
            height: 38,
            decoration: BoxDecoration(shape: BoxShape.circle, color: p.surfaceContainerLow),
            child: Center(child: PixelIcon('screenshot', size: 19, filled: on, color: on ? p.primary : p.onSurfaceVariant)),
          ),
          const SizedBox(width: 12),
          Expanded(
            child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              Text('Screenshot Handoff', style: PixelType.labelLarge.copyWith(color: p.onSurface)),
              Text(
                on ? (s.screenshotAutoCopyEnabled ? 'Preview & auto-copy on capture' : 'Floating preview on capture') : 'Show phone screenshots immediately on PC',
                style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant),
              ),
            ]),
          ),
          PixelSwitch(value: on, onChanged: (v) => s.screenshotHandoffEnabled = v),
        ]),
      ),
      PixelGroupRow(
        position: SegmentPosition.last,
        child: Row(children: [
          PixelIcon('sync_alt', size: 18, color: p.onSurfaceVariant),
          const SizedBox(width: 10),
          Text('Clipboard Transfer', style: PixelType.labelMedium.copyWith(color: p.onSurface)),
          if (env.clipboard.statusLine.isNotEmpty)
            Flexible(
              child: Text(' · ${env.clipboard.statusLine}', maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
            ),
          const Spacer(),
          PixelPillButton('Push', icon: 'arrow_upward', role: PillRole.surface, height: 32, enabled: env.tunnel.isActive, onPressed: env.clipboard.push),
          const SizedBox(width: 10),
          PixelPillButton('Pull', icon: 'arrow_downward', role: PillRole.surface, height: 32, enabled: env.tunnel.isActive, onPressed: env.clipboard.pull),
        ]),
      ),
    ]);
  }
}

class _StorageCard extends StatelessWidget {
  const _StorageCard();

  @override
  Widget build(BuildContext context) {
    final env = AppEnv.of(context);
    final p = context.palette;
    final st = env.files.storage;
    return PixelCard(
      radius: 24,
      padding: 20,
      child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
        if (st != null) ...[
          Row(children: [
            Container(
              width: 40,
              height: 40,
              decoration: BoxDecoration(shape: BoxShape.circle, color: p.surfaceContainerLow),
              child: Center(child: PixelIcon('storage', size: 20, filled: true, color: p.primaryContainer)),
            ),
            const SizedBox(width: 12),
            Expanded(
              child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                Text('${formatBytes(st.usedBytes.toInt())} of ${formatBytes(st.totalBytes.toInt())} used', style: PixelType.numeric(15, weight: 600).copyWith(color: p.onSurface)),
                Text('${formatBytes(st.freeBytes.toInt())} free', style: PixelType.numeric(12).copyWith(color: p.onSurfaceVariant)),
              ]),
            ),
            if (!st.allFilesAccess) const PixelStatusChip('All Files Access off', tone: ChipTone.error, padding: EdgeInsets.symmetric(horizontal: 10, vertical: 4)),
          ]),
          const SizedBox(height: 16),
          LayoutBuilder(builder: (context, c) {
            final frac = st.totalBytes == BigInt.zero ? 0.0 : st.usedBytes.toDouble() / st.totalBytes.toDouble();
            final spring = PixelMotion.defaultSpatial;
            return Stack(children: [
              Container(height: 12, decoration: ShapeDecoration(color: p.surfaceContainerLow, shape: const StadiumBorder())),
              AnimatedContainer(
                duration: spring.duration,
                curve: spring.curve,
                height: 12,
                width: (c.maxWidth * frac).clamp(12.0, c.maxWidth),
                decoration: ShapeDecoration(color: frac > 0.9 ? p.error : p.primaryContainer, shape: const StadiumBorder()),
              ),
            ]);
          }),
        ] else ...[
          Text('Phone Storage', style: PixelType.titleMedium.copyWith(color: p.onSurface)),
          const SizedBox(height: 4),
          Text(env.tunnel.isActive ? 'Loading storage summary…' : 'Connect your phone to inspect storage', style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
        ],
        const SizedBox(height: 16),
        Row(children: [
          PixelPillButton('Mount in Explorer', icon: 'folder_shared', role: PillRole.surface, height: 36, enabled: env.tunnel.isActive,
              onPressed: () => WorkspaceNav.of(context)(Section.files)),
          const SizedBox(width: 10),
          PixelPillButton('Browse Files', icon: 'folder', role: PillRole.surface, height: 36, onPressed: () => WorkspaceNav.of(context)(Section.files)),
        ]),
      ]),
    );
  }
}

class _MediaCard extends StatelessWidget {
  const _MediaCard();

  @override
  Widget build(BuildContext context) {
    final env = AppEnv.of(context);
    final p = context.palette;
    final m = env.telemetry.media;
    final art = env.telemetry.artwork;
    final has = m != null && m.available;
    String source() {
      if (m == null || m.package.isEmpty) return 'Now Playing';
      for (final a in env.appCatalog.apps) {
        if (a.package == m.package) return a.label;
      }
      return m.package;
    }

    final content = Padding(
      padding: const EdgeInsets.all(22),
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Row(children: [
          Container(
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 5),
            decoration: ShapeDecoration(color: p.surfaceContainerLow.withValues(alpha: 0.88), shape: const StadiumBorder()),
            child: Row(mainAxisSize: MainAxisSize.min, children: [
              PixelIcon('music_note', size: 15, filled: has, color: p.primaryContainer),
              const SizedBox(width: 6),
              Text(has ? source() : 'Now Playing', style: PixelType.labelSmall.copyWith(color: p.onSurface)),
            ]),
          ),
          const Spacer(),
          if (has) Text(m.isPlaying ? 'Playing' : 'Paused', style: PixelType.labelSmall.copyWith(color: m.isPlaying ? p.primary : p.onSurfaceVariant)),
        ]),
        const SizedBox(height: 18),
        if (has)
          Row(children: [
            if (art != null) ...[
              ClipRSuperellipse(borderRadius: BorderRadius.circular(14), child: Image.memory(art, width: 56, height: 56, fit: BoxFit.cover, gaplessPlayback: true)),
              const SizedBox(width: 14),
            ],
            Expanded(
              child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                Text(m.title, maxLines: 2, overflow: TextOverflow.ellipsis, style: PixelType.titleLarge.copyWith(color: p.onSurface)),
                Text([m.artist, m.album].where((s) => s.isNotEmpty).join(' — '), maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
              ]),
            ),
          ])
        else ...[
          Text('Nothing playing', style: PixelType.titleLarge.copyWith(color: p.onSurface)),
          const SizedBox(height: 4),
          Text(env.tunnel.isActive ? 'Start media playback on your phone to control it here.' : 'Connect your phone to see live media controls.',
              style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
        ],
        const SizedBox(height: 18),
        PixelSquigglyProgress(playing: has && m.isPlaying),
        if (has) ...[
          const SizedBox(height: 18),
          Row(mainAxisAlignment: MainAxisAlignment.center, children: [
            Opacity(
              opacity: m.canPrev ? 1 : 0.4,
              child: PixelIconCircle('skip_previous', size: 42, iconSize: 20, filled: true, color: p.surfaceContainerLow,
                  onPressed: m.canPrev ? () => env.telemetry.mediaCommand(dev.MediaCommand.prev) : null),
            ),
            const SizedBox(width: 14),
            _PlayButton(playing: m.isPlaying, onTap: env.telemetry.playPause),
            const SizedBox(width: 14),
            Opacity(
              opacity: m.canNext ? 1 : 0.4,
              child: PixelIconCircle('skip_next', size: 42, iconSize: 20, filled: true, color: p.surfaceContainerLow,
                  onPressed: m.canNext ? () => env.telemetry.mediaCommand(dev.MediaCommand.next) : null),
            ),
          ]),
        ],
      ]),
    );
    return ClipRSuperellipse(
      borderRadius: BorderRadius.circular(28),
      child: ColoredBox(
        color: p.surfaceContainerHigh,
        child: Stack(children: [
          if (has && art != null) ...[
            Positioned.fill(
              child: ImageFiltered(
                imageFilter: ImageFilter.blur(sigmaX: 34, sigmaY: 34),
                child: Opacity(opacity: p.isDark ? 0.26 : 0.20, child: Image.memory(art, fit: BoxFit.cover, gaplessPlayback: true)),
              ),
            ),
            Positioned.fill(
              child: DecoratedBox(
                decoration: BoxDecoration(
                  gradient: LinearGradient(
                    begin: Alignment.topCenter,
                    end: Alignment.bottomCenter,
                    colors: [p.surfaceContainerHigh.withValues(alpha: 0.65), p.surfaceContainerHigh.withValues(alpha: 0.92)],
                  ),
                ),
              ),
            ),
          ] else
            Positioned(
              right: -90,
              top: -70,
              child: ImageFiltered(
                imageFilter: ImageFilter.blur(sigmaX: 28, sigmaY: 28),
                child: Container(width: 180, height: 180, decoration: BoxDecoration(shape: BoxShape.circle, color: p.primaryContainer.withValues(alpha: 0.08))),
              ),
            ),
          content,
        ]),
      ),
    );
  }
}

/// 56x56: a circle when paused, corner 16 while playing.
class _PlayButton extends StatelessWidget {
  const _PlayButton({required this.playing, required this.onTap});

  final bool playing;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final spring = PixelMotion.fastSpatial;
    return GestureDetector(
      onTap: onTap,
      child: MouseRegion(
        cursor: SystemMouseCursors.click,
        child: AnimatedContainer(
          duration: spring.duration,
          curve: spring.curve,
          width: 56,
          height: 56,
          decoration: BoxDecoration(color: p.primaryContainer, borderRadius: BorderRadius.circular(playing ? 16 : 28)),
          child: Center(child: PixelIcon(playing ? 'pause' : 'play_arrow', size: 28, filled: true, color: p.onPrimaryContainer)),
        ),
      ),
    );
  }
}

class _RecentAlerts extends StatelessWidget {
  const _RecentAlerts();

  @override
  Widget build(BuildContext context) {
    final env = AppEnv.of(context);
    final p = context.palette;
    final n = env.notifications;
    final items = n.alerting.take(3).toList();
    final empty = n.active.isEmpty;
    Widget textButton(String label, Color color, VoidCallback? onTap) => GestureDetector(
          onTap: onTap,
          child: MouseRegion(cursor: onTap == null ? MouseCursor.defer : SystemMouseCursors.click, child: Text(label, style: PixelType.labelSmall.copyWith(color: color))),
        );
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      Row(children: [
        Text('Recent Alerts', style: PixelType.titleMedium.copyWith(color: p.onSurface)),
        const Spacer(),
        if (!empty) ...[
          textButton('See all', p.primary, () => WorkspaceNav.of(context)(Section.alerts)),
          const SizedBox(width: 6),
          Text('·', style: TextStyle(color: p.outline)),
          const SizedBox(width: 6),
        ],
        textButton('Clear all', empty ? p.outline : p.onSurfaceVariant, empty ? null : () => n.clearAll()),
      ]),
      const SizedBox(height: 10),
      if (items.isEmpty)
        PixelSegmentedGroup(children: [
          PixelGroupRow(
            position: SegmentPosition.single,
            child: Row(children: [
              const PixelCircularBadge('notifications_off', size: 36, iconSize: 18),
              const SizedBox(width: 12),
              Expanded(
                child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                  Text('No recent alerts', style: PixelType.labelLarge.copyWith(color: p.onSurface)),
                  Text(env.tunnel.isActive ? n.statusLine : 'Connect your phone to receive live alerts', style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
                ]),
              ),
            ]),
          ),
        ])
      else ...[
        Opacity(
          opacity: n.isLive ? 1 : 0.55,
          child: PixelSegmentedGroup(children: [
            for (var i = 0; i < items.length; i++) PixelGroupRow(position: SegmentPosition.of(i, items.length), child: _RecentAlertRow(item: items[i])),
          ]),
        ),
        if (!n.isLive) Padding(padding: const EdgeInsets.only(top: 6), child: Text(n.statusLine, style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant))),
      ],
    ]);
  }
}

class _RecentAlertRow extends StatefulWidget {
  const _RecentAlertRow({required this.item});

  final rn.Notif item;

  @override
  State<_RecentAlertRow> createState() => _RecentAlertRowState();
}

class _RecentAlertRowState extends State<_RecentAlertRow> {
  bool _copied = false;
  Timer? _revert;

  @override
  void dispose() {
    _revert?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final env = AppEnv.of(context);
    final p = context.palette;
    final it = widget.item;
    final otp = it.otp;
    final time = DateTime.fromMillisecondsSinceEpoch(it.postTimeMs.toInt());
    return Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
      PixelCircularBadge(it.redacted ? 'lock' : (otp != null ? 'sms' : 'notifications_active'),
          size: 36, iconSize: 18, highlighted: true, iconColor: otp != null ? p.primaryContainer : p.onSurfaceVariant),
      const SizedBox(width: 12),
      Expanded(
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Row(children: [
            Expanded(child: Text(it.appLabel.isEmpty ? it.package : it.appLabel, maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.labelLarge.copyWith(color: p.onSurface))),
            Text(clockLabel(time), style: PixelType.numeric(11).copyWith(color: p.onSurfaceVariant)),
            const SizedBox(width: 6),
            PixelIconCircle('close', size: 24, iconSize: 15, color: const Color(0x00000000), hoverColor: p.surfaceContainerHighest,
                iconColor: p.onSurfaceVariant, tooltip: 'Dismiss', onPressed: () => env.notifications.dismiss(it.key)),
          ]),
          if (it.redacted)
            Text('Hidden for privacy', style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant))
          else ...[
            if (it.title.isNotEmpty) Text(it.title, maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.labelMedium.copyWith(color: p.onSurface)),
            if (it.text.isNotEmpty) Text(it.text, maxLines: 2, overflow: TextOverflow.ellipsis, style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
          ],
          if (otp != null && !it.redacted) ...[
            const SizedBox(height: 8),
            GestureDetector(
              onTap: () {
                env.clipboard.copyConcealed(otp);
                setState(() => _copied = true);
                _revert?.cancel();
                _revert = Timer(const Duration(milliseconds: 1600), () {
                  if (mounted) setState(() => _copied = false);
                });
              },
              child: MouseRegion(
                cursor: SystemMouseCursors.click,
                child: Container(
                  padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
                  decoration: ShapeDecoration(color: p.primaryContainer, shape: const StadiumBorder()),
                  child: Row(mainAxisSize: MainAxisSize.min, children: [
                    PixelIcon(_copied ? 'check' : 'content_copy', size: 14, color: p.onPrimaryContainer),
                    const SizedBox(width: 6),
                    Text(_copied ? 'Copied' : 'Copy $otp', style: PixelType.numeric(12, weight: 600).copyWith(color: p.onPrimaryContainer)),
                  ]),
                ),
              ),
            ),
          ],
        ]),
      ),
    ]);
  }
}

String clockLabel(DateTime t) {
  final h = t.hour % 12 == 0 ? 12 : t.hour % 12;
  return '$h:${t.minute.toString().padLeft(2, '0')} ${t.hour < 12 ? 'AM' : 'PM'}';
}

/// Send to Phone sheet (480 wide, padding 24): link field, Send Link, Choose File…, Close.
Future<void> showSendToPhone(BuildContext context) {
  final env = AppEnv.read(context);
  return showDialog<void>(context: context, builder: (ctx) => AppEnvScope(env: env, child: const _SendToPhoneSheet()));
}

class _SendToPhoneSheet extends StatefulWidget {
  const _SendToPhoneSheet();

  @override
  State<_SendToPhoneSheet> createState() => _SendToPhoneSheetState();
}

class _SendToPhoneSheetState extends State<_SendToPhoneSheet> {
  final _link = TextEditingController();

  @override
  void dispose() {
    _link.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final env = AppEnv.of(context);
    final p = context.palette;
    final h = env.handoff;
    return Dialog(
      backgroundColor: p.surfaceContainerHigh,
      shape: RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(28)),
      child: SizedBox(
        width: 480,
        child: Padding(
          padding: const EdgeInsets.all(24),
          child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.stretch, children: [
            Row(children: [
              Container(
                width: 40,
                height: 40,
                decoration: BoxDecoration(shape: BoxShape.circle, color: p.primaryContainer),
                child: Center(child: PixelIcon('upload_file', size: 20, filled: true, color: p.onPrimaryContainer)),
              ),
              const SizedBox(width: 12),
              Text('Send to Phone', style: PixelType.titleMedium.copyWith(color: p.onSurface)),
            ]),
            const SizedBox(height: 16),
            Container(
              height: 38,
              padding: const EdgeInsets.symmetric(horizontal: 14),
              decoration: ShapeDecoration(color: p.surfaceContainerLow, shape: const StadiumBorder()),
              alignment: Alignment.centerLeft,
              child: TextField(
                controller: _link,
                style: PixelType.bodyMedium.copyWith(color: p.onSurface),
                decoration: InputDecoration(
                  isCollapsed: true,
                  border: InputBorder.none,
                  hintText: 'https://…',
                  hintStyle: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant),
                ),
                onSubmitted: (v) => h.sendUrl(v),
              ),
            ),
            if (h.statusLine.isNotEmpty) ...[
              const SizedBox(height: 10),
              Text(h.statusLine, style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
            ],
            const SizedBox(height: 16),
            Row(children: [
              PixelPillButton('Send Link', icon: 'link', role: PillRole.primary, enabled: !h.isSending, onPressed: () => h.sendUrl(_link.text)),
              const SizedBox(width: 10),
              PixelPillButton('Choose File…', role: PillRole.tonal, enabled: !h.isSending, onPressed: () async {
                final f = await openFile();
                if (f != null) await h.sendFile(f.path);
              }),
              const Spacer(),
              PixelPillButton('Close', role: PillRole.surface, onPressed: () => Navigator.of(context).pop()),
            ]),
          ]),
        ),
      ),
    );
  }
}
