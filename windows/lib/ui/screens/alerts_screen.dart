// Port of UI/AlertsView.swift (docs/mac-design-spec.md "Alerts").
// Notification content is rendered from memory only; nothing here logs or persists it.

import 'dart:async';

import 'package:flutter/widgets.dart';
import 'package:material_ui/material_ui.dart' show TextField, InputDecoration, InputBorder;

import '../../app/env.dart';
import '../../src/rust/api/notifications.dart' as rn;
import '../../src/rust/api/phone_apps.dart' as apps;
import '../../src/rust/api/types.dart';
import '../../theme/motion.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../pixel/buttons.dart';
import '../pixel/controls.dart';
import '../pixel/surfaces.dart';
import '../pixel/tactile.dart';
import '../shell/nav_pill.dart';
import 'home_screen.dart' show clockLabel;

class AlertsScreen extends StatefulWidget {
  const AlertsScreen({super.key});

  @override
  State<AlertsScreen> createState() => _AlertsScreenState();
}

class _AlertsScreenState extends State<AlertsScreen> {
  String? _banner;
  bool _showQuiet = false;

  @override
  Widget build(BuildContext context) {
    final env = AppEnv.of(context);
    final p = context.palette;
    final n = env.notifications;
    final alerts = n.alerting;
    final quiet = n.quiet;
    final any = n.active.isNotEmpty;
    final connected = env.tunnel.isActive;

    return Stack(children: [
      Padding(
        padding: const EdgeInsets.fromLTRB(28, 20, 28, 0),
        child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          Row(children: [
            Text('Alerts', style: PixelType.headlineMedium.copyWith(color: p.onSurface)),
            const SizedBox(width: 10),
            Container(
              padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 4),
              decoration: ShapeDecoration(color: p.surfaceContainerHigh, shape: const StadiumBorder()),
              child: Text('${alerts.length} Active', style: PixelType.numeric(12, weight: 600).copyWith(color: p.primary)),
            ),
          ]),
          const SizedBox(height: 4),
          Text(connected ? n.statusLine : 'Connect your phone to receive live notifications.', style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
          const SizedBox(height: 16),
          Row(children: [
            PixelFilterChip('Floating Alerts', icon: 'flip_to_front', selected: env.settings.floatingAlertsEnabled,
                onTap: () => n.setFloatingAlerts(!env.settings.floatingAlertsEnabled)),
            const SizedBox(width: 8),
            PixelFilterChip('Hide Sensitive', icon: 'visibility_off', selected: env.settings.hideSensitiveApps,
                onTap: () => n.setHideSensitive(!env.settings.hideSensitiveApps)),
            const SizedBox(width: 8),
            PixelFilterChip('Test Alert', icon: 'notifications_active', selected: false, showCheckmark: false, onTap: n.showTestAlert),
          ]),
          if (n.staleBanner != null) ...[const SizedBox(height: 16), PixelBanner(message: n.staleBanner!, tone: BannerTone.stale)],
          if (_banner != null) ...[
            const SizedBox(height: 16),
            PixelBanner(message: _banner!, action: 'Dismiss', onAction: () => setState(() => _banner = null)),
          ],
          const SizedBox(height: 16),
          Expanded(
            child: !any
                ? Padding(
                    padding: const EdgeInsets.only(bottom: 64 + floatingNavClearance),
                    child: PixelEmptyState(
                      icon: 'notifications_off',
                      title: 'No Active Notifications',
                      message: connected ? n.statusLine : 'Connect your phone to receive live alerts.',
                    ),
                  )
                : SingleChildScrollView(
                    padding: const EdgeInsets.only(bottom: 84 + floatingNavClearance),
                    child: AnimatedOpacity(
                      opacity: n.isLive ? 1 : 0.55,
                      duration: PixelMotion.defaultEffects.duration,
                      child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
                        if (alerts.isEmpty)
                          Padding(padding: const EdgeInsets.only(left: 4), child: Text('No new alerts', style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)))
                        else
                          _group(alerts),
                        if (quiet.isNotEmpty) ...[
                          const SizedBox(height: 16),
                          PixelTactile(
                            onTap: () => setState(() => _showQuiet = !_showQuiet),
                            semanticLabel: _showQuiet ? 'Hide ongoing and silent notifications' : 'Show ongoing and silent notifications',
                            focusShape: FocusShape.rounded,
                            focusRadius: 8,
                            builder: (context, _, _) => Padding(
                              padding: const EdgeInsets.only(left: 4),
                              child: Row(children: [
                                Text('Ongoing & silent', style: PixelType.labelLarge.copyWith(color: p.onSurfaceVariant)),
                                const SizedBox(width: 8),
                                Container(
                                  padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 2),
                                  decoration: ShapeDecoration(color: p.surfaceContainerHigh, shape: const StadiumBorder()),
                                  child: Text('${quiet.length}', style: PixelType.numeric(12, weight: 600).copyWith(color: p.onSurfaceVariant)),
                                ),
                                const SizedBox(width: 8),
                                PixelIcon(_showQuiet ? 'expand_less' : 'expand_more', size: 18, color: p.onSurfaceVariant),
                                const Spacer(),
                              ]),
                            ),
                          ),
                          if (_showQuiet) ...[const SizedBox(height: 10), _group(quiet)],
                        ],
                      ]),
                    ),
                  ),
          ),
        ]),
      ),
      // Floating bottom bar: summary capsule + Clear all, lifted above the nav pill.
      Positioned(
        left: 28,
        right: 28,
        bottom: 92,
        child: Row(children: [
          Container(
            height: 40,
            padding: const EdgeInsets.symmetric(horizontal: 16),
            decoration: ShapeDecoration(color: p.surfaceContainerHigh, shape: const StadiumBorder()),
            child: Row(mainAxisSize: MainAxisSize.min, children: [
              Container(width: 8, height: 8, decoration: BoxDecoration(shape: BoxShape.circle, color: connected && n.isLive ? p.primaryContainer : p.outline)),
              const SizedBox(width: 8),
              Text('${alerts.length} active notifications', style: PixelType.numeric(12).copyWith(color: p.onSurfaceVariant)),
            ]),
          ),
          const Spacer(),
          PixelPillButton('Clear all', icon: 'clear_all', role: any ? PillRole.primary : PillRole.tonal, height: 44, enabled: any, onPressed: () async {
            final err = await n.clearAll();
            if (mounted) setState(() => _banner = err);
          }),
        ]),
      ),
    ]);
  }

  Widget _group(List<rn.Notif> items) => PixelSegmentedGroup(children: [
        for (var i = 0; i < items.length; i++)
          PixelGroupRow(
            key: ValueKey(items[i].key),
            position: SegmentPosition.of(i, items.length),
            padding: const EdgeInsets.fromLTRB(18, 16, 18, 16),
            child: NotificationRow(item: items[i], onMessage: (m) => setState(() => _banner = m)),
          ),
      ]);
}

class NotificationRow extends StatefulWidget {
  const NotificationRow({super.key, required this.item, required this.onMessage});

  final rn.Notif item;
  final ValueChanged<String?> onMessage;

  @override
  State<NotificationRow> createState() => _NotificationRowState();
}

class _NotificationRowState extends State<NotificationRow> {
  bool _replying = false;
  bool _busy = false;
  bool _copied = false;
  final _reply = TextEditingController();
  Timer? _revert;

  @override
  void dispose() {
    _revert?.cancel();
    _reply.clear();
    _reply.dispose();
    super.dispose();
  }

  Future<void> _run(Future<String?> Function() op) async {
    setState(() => _busy = true);
    final err = await op();
    if (!mounted) return;
    setState(() => _busy = false);
    widget.onMessage(err);
  }

  Future<void> _sendReply() async {
    final text = _reply.text.trim();
    if (text.isEmpty) return;
    final env = AppEnv.read(context);
    await _run(() async {
      final err = await env.notifications.reply(widget.item.key, text);
      if (err == null && mounted) {
        _reply.clear();
        setState(() => _replying = false);
      }
      return err;
    });
  }

  @override
  Widget build(BuildContext context) {
    final env = AppEnv.of(context);
    final p = context.palette;
    final it = widget.item;
    final otp = it.otp;
    final hasReply = it.actions.any((a) => a.hasReply);
    final time = DateTime.fromMillisecondsSinceEpoch(it.postTimeMs.toInt());
    return Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
      Container(
        width: 42,
        height: 42,
        decoration: ShapeDecoration(color: p.surfaceContainerLow, shape: squircle(14)),
        child: Center(
          child: PixelIcon(it.redacted ? 'lock' : (otp != null ? 'security' : 'notifications_active'),
              size: 20, filled: true, color: otp != null ? p.primaryContainer : p.onSurfaceVariant),
        ),
      ),
      const SizedBox(width: 14),
      Expanded(
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Row(children: [
            Flexible(child: Text(it.appLabel.isEmpty ? it.package : it.appLabel, maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.titleMedium.copyWith(color: p.onSurface))),
            if (it.isOngoing) ...[
              const SizedBox(width: 8),
              Container(
                padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 3),
                decoration: ShapeDecoration(color: p.surfaceContainerLow, shape: const StadiumBorder()),
                child: Text('Ongoing', style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
              ),
            ],
            const SizedBox(width: 8),
            Text('·', style: TextStyle(color: p.outline)),
            const SizedBox(width: 8),
            Text(clockLabel(time), style: PixelType.numeric(11).copyWith(color: p.onSurfaceVariant)),
          ]),
          const SizedBox(height: 8),
          if (it.redacted) ...[
            Text('Hidden for privacy', style: PixelType.labelLarge.copyWith(color: p.onSurfaceVariant)),
            Text('Content from this app is not shown on the PC.', style: PixelType.bodyMedium.copyWith(color: p.outline)),
          ] else ...[
            if (it.title.isNotEmpty) Text(it.title, style: PixelType.labelLarge.copyWith(color: p.onSurface)),
            if (it.text.isNotEmpty) Text(it.text, style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
          ],
          if (_replying) ...[
            const SizedBox(height: 8),
            Container(
              height: 40,
              padding: const EdgeInsets.only(left: 14, right: 5),
              decoration: ShapeDecoration(color: p.surfaceContainerLow, shape: const StadiumBorder()),
              child: Row(children: [
                Expanded(
                  child: TextField(
                    controller: _reply,
                    autofocus: true,
                    style: PixelType.bodyMedium.copyWith(color: p.onSurface),
                    decoration: InputDecoration(isCollapsed: true, border: InputBorder.none, hintText: 'Reply…', hintStyle: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
                    onSubmitted: (_) => _sendReply(),
                    onChanged: (_) => setState(() {}),
                  ),
                ),
                Opacity(
                  opacity: _reply.text.trim().isEmpty ? 0.45 : 1,
                  child: PixelIconCircle('arrow_upward', size: 30, iconSize: 16, weight: IconWeight.bold, color: p.primaryContainer,
                      iconColor: p.onPrimaryContainer, tooltip: 'Send', onPressed: _busy || _reply.text.trim().isEmpty ? null : _sendReply),
                ),
              ]),
            ),
          ],
          const SizedBox(height: 10),
          Wrap(spacing: 8, runSpacing: 8, crossAxisAlignment: WrapCrossAlignment.center, children: [
            if (otp != null && !it.redacted)
              PixelPillButton(_copied ? 'Copied' : 'Copy $otp', icon: _copied ? 'check' : 'content_copy', role: PillRole.primary, height: 32, onPressed: () {
                env.clipboard.copyConcealed(otp);
                setState(() => _copied = true);
                _revert?.cancel();
                _revert = Timer(const Duration(milliseconds: 1600), () {
                  if (mounted) setState(() => _copied = false);
                });
              }),
            if (hasReply && !it.redacted)
              PixelPillButton(_replying ? 'Cancel Reply' : 'Reply', icon: 'reply', role: _replying ? PillRole.primary : PillRole.surface, height: 32,
                  onPressed: () => setState(() => _replying = !_replying)),
            for (final a in it.actions.where((a) => !a.hasReply))
              PixelPillButton(a.title, role: PillRole.surface, height: 32, enabled: !_busy,
                  onPressed: () => _run(() => env.notifications.action(it.key, a.index))),
            PixelPillButton('Open on Phone', icon: 'open_in_new', role: PillRole.surface, height: 32, onPressed: () async {
              try {
                await apps.openAppOnPhone(pkg: it.package);
              } on BridgeError catch (e) {
                widget.onMessage(e.message);
              }
            }),
            PixelPillButton('Dismiss', icon: 'close', role: PillRole.surface, height: 32, enabled: !_busy,
                onPressed: () => _run(() => env.notifications.dismiss(it.key))),
          ]),
        ]),
      ),
    ]);
  }
}
