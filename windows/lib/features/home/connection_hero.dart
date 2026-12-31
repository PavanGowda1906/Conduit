// Home: the connection hero. The phone, the honest session state (core/session_copy.dart) in words, an icon and
// a colour, the route chips and the actions that make sense in that state. USB hints never show a serial.

import 'dart:async';

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../../core/failure_copy.dart';
import '../../core/session_copy.dart';
import '../../design/look.dart';
import '../../shell/conduit_shell.dart';
import '../../theme/palette.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../../ui/pixel/buttons.dart';
import '../../ui/pixel/surfaces.dart';
import '../settings/settings_page.dart';

/// Short route words for the chip. Only the route the session is really on, never a hoped-for one.
String routeLabel(ConnectionRoute r) => switch (r) {
      ConnectionRoute.usb => 'USB',
      ConnectionRoute.wifiLan => 'Wi-Fi · local network',
      ConnectionRoute.wifiDirect => 'Wi-Fi Direct',
      ConnectionRoute.wifiUpstream => 'Wi-Fi · router hop',
      ConnectionRoute.wifiBle => 'Wi-Fi · found over Bluetooth',
      ConnectionRoute.searching => 'Searching',
      ConnectionRoute.disconnected => 'Offline',
      ConnectionRoute.error => 'Connection error',
    };

String transportLabel(TransportMode m) => switch (m) {
      TransportMode.auto => 'Auto',
      TransportMode.usbOnly => 'USB only',
      TransportMode.wifiOnly => 'Wi-Fi only',
    };

Color toneColor(PixelPalette p, SessionTone t) => switch (t) {
      SessionTone.good => p.primary,
      SessionTone.working => p.onSurfaceVariant,
      SessionTone.warning => p.error,
      SessionTone.off => p.outline,
    };

class ConnectionHero extends StatefulWidget {
  const ConnectionHero({super.key});

  @override
  State<ConnectionHero> createState() => _ConnectionHeroState();
}

class _ConnectionHeroState extends State<ConnectionHero> {
  StreamSubscription<UsbPresence>? _usbSub;
  UsbPresence? _usb;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _usbSub ??= context.envRead.api.usbPresence.listen((u) {
      if (mounted) setState(() => _usb = u);
    });
  }

  @override
  void dispose() {
    _usbSub?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    return ListenableBuilder(
      listenable: Listenable.merge([env.session, env.phones, env.settings]),
      builder: (context, _) {
        final s = env.session.value;
        final roster = env.phones.value;
        final paired = roster?.phones.isNotEmpty ?? true;
        final copy = sessionCopy(s, paired: paired);
        return _HeroBody(session: s, paired: paired, phone: roster?.active, copy: copy, usb: _usb, mode: env.currentSettings.connection.transportMode);
      },
    );
  }
}

class _HeroBody extends StatelessWidget {
  const _HeroBody({required this.session, required this.paired, required this.phone, required this.copy, required this.usb, required this.mode});

  final SessionSnapshot? session;
  final bool paired;
  final PairedPhone? phone;
  final SessionCopy copy;
  final UsbPresence? usb;
  final TransportMode mode;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final s = session;
    final color = toneColor(p, copy.tone);
    final phase = s?.phase;
    final live = phase == SessionPhase.connected || phase == SessionPhase.hold;
    final usbIn = usb?.attached ?? s?.usbPresent ?? false;
    final noCompanion = usb != null && usb!.attached && !usb!.companionPresent;
    final err = s?.lastError;
    final chips = <Widget>[
      if (s != null && paired)
        PixelStatusChip(live ? routeLabel(s.route) : switch (phase) { SessionPhase.connecting => 'Connecting', SessionPhase.backoff => 'Retrying', _ => routeLabel(s.route) },
            tone: live ? ChipTone.positive : ChipTone.neutral, icon: live ? (s.route == ConnectionRoute.usb ? 'usb' : 'wifi') : copy.icon),
      if (live && s!.route != ConnectionRoute.usb && s.lanLocalAddress != null) PixelStatusChip('This PC: ${s.lanLocalAddress}', icon: 'lan'),
      if (noCompanion)
        const PixelStatusChip('Phone on USB · companion app not answering', tone: ChipTone.error, icon: 'usb')
      else if (usbIn && s?.route != ConnectionRoute.usb)
        const PixelStatusChip('USB cable in', icon: 'cable'),
      if (paired && mode != TransportMode.auto) PixelStatusChip('Mode: ${transportLabel(mode)}', icon: 'tune'),
    ];
    return Container(
      key: const ValueKey('home.hero'),
      padding: const EdgeInsets.all(24),
      decoration: surfaceDecoration(context, base: p.surfaceContainerHigh, radius: 28),
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Container(
            width: 56,
            height: 56,
            decoration: BoxDecoration(shape: BoxShape.circle, color: copy.tone == SessionTone.good ? p.primaryContainer : p.surfaceContainerLow),
            child: Center(child: PixelIcon(copy.icon, size: 28, filled: copy.tone == SessionTone.good, color: copy.tone == SessionTone.good ? p.onPrimaryContainer : color)),
          ),
          const SizedBox(width: 18),
          Expanded(
            child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              Text(paired ? (phone?.label ?? 'Your phone') : 'Welcome to Conduit',
                  maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.headlineMedium.copyWith(color: p.onSurface)),
              if (paired && phone?.model != null)
                Text([phone!.model!, if (phone!.androidVersion != null) 'Android ${phone!.androidVersion}'].join(' · '),
                    style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
              const SizedBox(height: 8),
              // Title and detail in one line: words carry the state, the dot colour only repeats it.
              Semantics(
                liveRegion: true,
                child: Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
                  Padding(padding: const EdgeInsets.only(top: 6), child: Container(width: 8, height: 8, decoration: BoxDecoration(shape: BoxShape.circle, color: color))),
                  const SizedBox(width: 8),
                  Expanded(
                    child: Text.rich(TextSpan(children: [
                      TextSpan(text: copy.title, style: PixelType.labelLarge.copyWith(color: p.onSurface)),
                      TextSpan(text: ' · ${copy.detail}', style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
                    ])),
                  ),
                ]),
              ),
              if (!live && err != null && err != FailureCode.phoneOffline) ...[
                const SizedBox(height: 4),
                Text('${failureTitle(err)}. ${failureHint(err)}', style: PixelType.labelMedium.copyWith(color: p.error)),
              ],
              if (chips.isNotEmpty) ...[
                const SizedBox(height: 12),
                Wrap(spacing: 8, runSpacing: 8, children: chips),
              ],
            ]),
          ),
        ]),
        const SizedBox(height: 18),
        Wrap(spacing: 10, runSpacing: 10, children: _actions(context, s)),
      ]),
    );
  }

  List<Widget> _actions(BuildContext context, SessionSnapshot? s) {
    final env = context.envRead;
    final nav = ShellNav.of(context);
    final settings = PixelPillButton('Connection settings', icon: 'tune', role: PillRole.surface, onPressed: () => nav.openSettings(SettingsSectionId.connection));
    if (s == null) return const [];
    if (!paired) {
      return [PixelPillButton('Pair a phone', icon: 'qr_code_2', role: PillRole.primary, onPressed: () => nav.openSettings(SettingsSectionId.phones))];
    }
    final probe = PixelPillButton('Probe now', icon: 'refresh', role: PillRole.surface, onPressed: () => env.messages.run(env.api.probeNow, done: 'Looking for the phone now'));
    final disconnect = PixelPillButton('Disconnect', icon: 'link_off', role: PillRole.surface, onPressed: () => env.messages.run(env.api.disconnect, done: 'Disconnected'));
    return switch (s.phase) {
      SessionPhase.connected => [
          disconnect,
          probe,
          PixelPillButton('Hold route', icon: 'lock', role: PillRole.surface, tooltip: 'Stay on this route until you release it', onPressed: () => env.messages.run(() => env.api.setRouteHold(true), done: 'Route held')),
          settings,
        ],
      SessionPhase.hold => [
          PixelPillButton('Release route', icon: 'lock', role: PillRole.primary, onPressed: () => env.messages.run(() => env.api.setRouteHold(false), done: 'Route released')),
          disconnect,
        ],
      SessionPhase.connecting => [PixelPillButton('Cancel', icon: 'close', role: PillRole.surface, onPressed: () => env.messages.run(env.api.disconnect))],
      // Offline: the page body offers Connect (OfflineState); the hero offers a probe and the settings.
      SessionPhase.backoff || SessionPhase.idle => [probe, settings],
    };
  }
}
