// Zero-click USB pairing: when a phone on USB offers to pair, a modal panel shows its security code (SAS) and
// waits for the user. Nothing is ever accepted without a click on Pair; the offer ends on Decline, Escape, or when
// it expires. Mount once around the shell content: UsbOfferListener(child: ...).

import 'dart:async';

import 'package:flutter/services.dart' show LogicalKeyboardKey;
import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../../core/failure_copy.dart';
import '../../design/look.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../../ui/pixel/buttons.dart';
import '../../ui/pixel/surfaces.dart';
import 'phones_common.dart';

class UsbOfferListener extends StatefulWidget {
  const UsbOfferListener({super.key, required this.child});

  final Widget child;

  @override
  State<UsbOfferListener> createState() => UsbOfferListenerState();
}

class UsbOfferListenerState extends State<UsbOfferListener> {
  late final ConduitEnv _env = context.envRead;
  StreamSubscription<UsbPairOffer>? _sub;
  final List<(UsbPairOffer, DateTime)> _queue = [];
  bool _busy = false;
  ConduitFailure? _failure;

  /// The offer on screen, if any.
  UsbPairOffer? get current => _queue.isEmpty ? null : _queue.first.$1;

  @override
  void initState() {
    super.initState();
    _sub = _env.api.usbPairOffers.listen((o) {
      if (!mounted || _queue.any((q) => q.$1.offerId == o.offerId)) return;
      setState(() => _queue.add((o, pairingDeadline(o.expiresAt))));
    });
  }

  @override
  void dispose() {
    _sub?.cancel();
    super.dispose();
  }

  void _next() => setState(() {
        if (_queue.isNotEmpty) _queue.removeAt(0);
        _failure = null;
        _busy = false;
      });

  Future<void> _accept() async {
    final o = current;
    if (o == null || _busy) return;
    setState(() {
      _busy = true;
      _failure = null;
    });
    try {
      await _env.api.acceptUsbPair(o.offerId);
      _env.messages.success('Paired with ${o.deviceLabel ?? 'the phone'}');
      if (mounted) _next();
    } on ConduitFailure catch (f) {
      if (!mounted) return;
      if (f.code == FailureCode.pairingTimeout || f.code == FailureCode.notFound) return _expired();
      setState(() {
        _failure = f;
        _busy = false;
      });
    }
  }

  Future<void> _decline() async {
    final o = current;
    if (o == null) return;
    _next();
    await _env.messages.run(() => _env.api.declineUsbPair(o.offerId), done: 'Pairing declined');
  }

  void _expired() {
    if (current == null) return;
    _next();
    _env.messages.show(const AppMessage('The USB pairing offer expired. Unplug and plug the phone in again to get a new one.', tone: MessageTone.warning));
  }

  @override
  Widget build(BuildContext context) {
    final o = current;
    return Stack(children: [
      Positioned.fill(child: ExcludeSemantics(excluding: o != null, child: widget.child)),
      if (o != null)
        Positioned.fill(
          child: CallbackShortcuts(
            bindings: {const SingleActivator(LogicalKeyboardKey.escape): _decline},
            child: FocusScope(
              autofocus: true,
              child: Stack(children: [
                const ModalBarrier(dismissible: false, color: Color(0x66000000)),
                Center(child: _OfferPanel(key: ValueKey(o.offerId), offer: o, deadline: _queue.first.$2, busy: _busy, failure: _failure, onAccept: _accept, onDecline: _decline, onExpired: _expired)),
              ]),
            ),
          ),
        ),
    ]);
  }
}

class _OfferPanel extends StatelessWidget {
  const _OfferPanel({super.key, required this.offer, required this.deadline, required this.busy, required this.failure, required this.onAccept, required this.onDecline, required this.onExpired});

  final UsbPairOffer offer;
  final DateTime deadline;
  final bool busy;
  final ConduitFailure? failure;
  final VoidCallback onAccept;
  final VoidCallback onDecline;
  final VoidCallback onExpired;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final name = offer.deviceLabel ?? 'A phone';
    final f = failure;
    return Semantics(
      scopesRoute: true,
      namesRoute: true,
      explicitChildNodes: true,
      label: 'USB pairing offer',
      child: Container(
        key: const Key('usb-offer-panel'),
        width: 440,
        margin: const EdgeInsets.all(16),
        padding: const EdgeInsets.all(24),
        // Opaque in both looks: the panel sits over content, and the code must read clearly.
        decoration: ShapeDecoration(color: p.surfaceContainerHigh, shape: lookShape(28)),
        child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          const PanelHeader(icon: 'usb', title: 'Pair the phone on USB?'),
          const SizedBox(height: 12),
          Text('$name is plugged in and asks to pair with this PC.', style: PixelType.bodyMedium.copyWith(color: p.onSurface)),
          const SizedBox(height: 16),
          Text('Security code', style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
          SasCode(offer.sas),
          const SizedBox(height: 8),
          Text('Pair only if the phone shows exactly the same code. If it does not, decline: another device may be trying to pair.',
              style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
          if (f != null) ...[const SizedBox(height: 12), PixelBanner(message: '${failureTitle(f.code)}. ${failureHint(f.code)}', tone: BannerTone.error)],
          const SizedBox(height: 20),
          Row(children: [
            ExpiryCountdown(deadline: deadline, onExpired: onExpired),
            const Spacer(),
            PixelPillButton('Decline', role: PillRole.surface, onPressed: onDecline),
            const SizedBox(width: 8),
            PixelPillButton(busy ? 'Pairing…' : 'Codes match, pair', icon: 'link', role: PillRole.primary, enabled: !busy, onPressed: onAccept),
          ]),
        ]),
      ),
    );
  }
}
