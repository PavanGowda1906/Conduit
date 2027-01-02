// The call card on the Alerts page: ringing (Answer / Decline) or on a call (Hang up). The phone does not share
// who is calling, so the card never shows a name or number.

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../../design/look.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../../ui/pixel/buttons.dart';

class CallCard extends StatelessWidget {
  const CallCard({super.key, required this.call});

  final CallState call;

  @override
  Widget build(BuildContext context) {
    final env = context.envRead;
    final p = context.palette;
    final ringing = call.phase == CallPhase.ringing;
    return Container(
      padding: const EdgeInsets.fromLTRB(20, 18, 20, 18),
      decoration: surfaceDecoration(context, base: ringing ? p.primaryContainer : p.surfaceContainerHigh, radius: 28),
      child: Row(children: [
        Container(
          width: 48,
          height: 48,
          decoration: BoxDecoration(shape: BoxShape.circle, color: ringing ? p.primary : p.surfaceContainerLow),
          child: Center(child: PixelIcon(ringing ? 'ring_volume' : 'phone_in_talk', size: 24, filled: true, color: ringing ? p.onPrimary : p.primary)),
        ),
        const SizedBox(width: 16),
        Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Semantics(liveRegion: true, child: Text(ringing ? 'Incoming call' : 'On a call', style: PixelType.titleLarge.copyWith(color: ringing ? p.onPrimaryContainer : p.onSurface))),
            const SizedBox(height: 2),
            Text(
              !call.canControl
                  ? 'Use the phone. To do it here, allow Conduit the Phone permission there.'
                  : (ringing ? 'Your phone is ringing. It does not share who is calling.' : 'Talk on the phone. Hang up here or on the phone.'),
              style: PixelType.bodyMedium.copyWith(color: ringing ? p.onPrimaryContainer.withValues(alpha: 0.8) : p.onSurfaceVariant),
            ),
          ]),
        ),
        const SizedBox(width: 12),
        if (!call.canControl)
          const SizedBox.shrink()
        else if (ringing) ...[
          PixelPillButton('Decline', icon: 'call_end', role: PillRole.destructive, height: 42, onPressed: () => env.messages.run(env.api.declineCall, done: 'Call declined')),
          const SizedBox(width: 8),
          PixelPillButton('Answer', icon: 'call', role: PillRole.surface, height: 42, onPressed: () => env.messages.run(env.api.answerCall, done: 'Answered: talk on the phone')),
        ] else
          PixelPillButton('Hang up', icon: 'call_end', role: PillRole.destructive, height: 42, onPressed: () => env.messages.run(env.api.declineCall, done: 'Call ended')),
      ]),
    );
  }
}
