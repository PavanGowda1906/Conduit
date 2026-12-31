// Home: the connection hero, what the phone hands over (confirm cards), then, while online, the phone's
// battery / network / storage, quick actions, Now Playing and Send to phone. Offline it says why and how to
// connect instead of showing stale tiles.

import 'dart:async';

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../../shell/page.dart';
import '../../ui/pixel/surfaces.dart';
import 'connection_hero.dart';
import 'incoming_cards.dart';
import 'now_playing_card.dart';
import 'quick_actions.dart';
import 'send_to_phone.dart';
import 'telemetry_tiles.dart';

class HomePage extends StatefulWidget {
  const HomePage({super.key});

  @override
  State<HomePage> createState() => _HomePageState();
}

class _HomePageState extends State<HomePage> {
  final List<HandoffRequest> _handoffs = [];
  final List<IncomingShare> _shares = [];
  final List<StreamSubscription<Object?>> _subs = [];

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_subs.isNotEmpty) return;
    final api = context.envRead.api;
    _subs
      ..add(api.incomingHandoff.listen((h) => _update(() => _handoffs.add(h))))
      ..add(api.incomingShares.listen((s) => _update(() => _shares.add(s))));
  }

  void _update(VoidCallback f) {
    if (mounted) setState(f);
  }

  @override
  void dispose() {
    for (final s in _subs) {
      s.cancel();
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    return ListenableBuilder(
      listenable: env.session,
      builder: (context, _) {
        final phase = env.session.value?.phase;
        return ConduitPage(title: 'Home', children: [
          const ConnectionHero(),
          if (env.capabilities.supportLevel == SupportLevel.bestEffort)
            const PixelBanner(
              message: 'Windows 10: best-effort support. Windows Hello, Bluetooth proximity and system toasts are off here; '
                  'each setting says why. Windows 11 turns them on.',
            ),
          for (final h in _handoffs) HandoffCard(key: ValueKey(h.id), request: h, onDecided: () => _update(() => _handoffs.remove(h))),
          for (final s in _shares) ShareCard(key: ValueKey(s.id), share: s, onDecided: () => _update(() => _shares.remove(s))),
          if (env.online)
            const _OnlineBody()
          else if (phase == SessionPhase.connecting)
            const LoadingState(label: 'Connecting to the phone…')
          else if (phase == SessionPhase.hold)
            const PixelBanner(message: 'The route is held, so phone features wait until you release it.', tone: BannerTone.stale)
          else if (env.session.value != null)
            const OfflineState(what: 'battery, media and quick actions'),
        ]);
      },
    );
  }
}

class _OnlineBody extends StatelessWidget {
  const _OnlineBody();

  @override
  Widget build(BuildContext context) {
    final left = Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: const [
      SectionTitle('Phone'),
      TelemetryTiles(),
      SizedBox(height: 20),
      SectionTitle('Quick actions'),
      QuickActions(),
    ]);
    final right = Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: const [
      SectionTitle('Now Playing'),
      NowPlayingCard(),
      SizedBox(height: 20),
      SectionTitle('Send to phone'),
      SendToPhoneComposer(),
    ]);
    return LayoutBuilder(builder: (context, c) {
      if (c.maxWidth < 860) return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [left, const SizedBox(height: 20), right]);
      final rightWidth = (c.maxWidth * 0.40).clamp(340.0, 440.0);
      return Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Expanded(child: left),
        const SizedBox(width: 22),
        SizedBox(width: rightWidth, child: right),
      ]);
    });
  }
}
