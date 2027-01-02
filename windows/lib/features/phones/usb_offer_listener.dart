// Pairing over USB: when a phone with Conduit is plugged in while none is paired, a modal panel asks first (with
// the warning about the old computer), then pairs, then shows the security code (SAS). Nothing is saved or
// connected before "Codes match"; Cancel, Escape and time running out end it on both sides. Mount once around the
// shell content: UsbOfferListener(child: ...).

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
  final List<StreamSubscription<Object?>> _subs = [];
  final List<(UsbPairOffer, DateTime)> _queue = [];

  /// The attempt for the offer on screen, once the user clicked Continue.
  PairingSession? _session;
  DateTime? _deadline;
  bool _busy = false;
  ConduitFailure? _failure;

  /// The offer on screen, if any.
  UsbPairOffer? get current => _queue.isEmpty ? null : _queue.first.$1;

  @override
  void initState() {
    super.initState();
    _subs
      ..add(_env.api.usbPairOffers.listen((o) {
        if (!mounted || _queue.any((q) => q.$1.offerId == o.offerId)) return;
        setState(() => _queue.add((o, pairingDeadline(o.expiresAt))));
      }))
      ..add(_env.api.pairing.listen((s) {
        // Known before startUsbPairing returns, so Cancel also works while the phone is still answering.
        if (!mounted || s.method != PairingMethod.usbZeroClick || current == null) return;
        if (s.id != _session?.id && !(_session == null && _busy)) return;
        setState(() => _show(s));
        // The host's clock ran out first. While a step runs, its result says what happened.
        if (s.stage == PairingStage.expired && !_busy) _expired();
      }));
  }

  @override
  void dispose() {
    for (final s in _subs) {
      s.cancel();
    }
    final s = _session;
    if (s != null && !s.isFinished) unawaited(_env.api.cancelPairing(s.id).catchError((Object _) {}));
    super.dispose();
  }

  void _show(PairingSession s) {
    if (s.expiresAt != _session?.expiresAt) _deadline = pairingDeadline(s.expiresAt);
    _session = s;
  }

  void _next() => setState(() {
        if (_queue.isNotEmpty) _queue.removeAt(0);
        _session = null;
        _deadline = null;
        _failure = null;
        _busy = false;
      });

  /// Continue, and later Codes match.
  Future<void> _step(Future<PairingSession> Function() run) async {
    final o = current;
    if (o == null || _busy) return;
    setState(() {
      _busy = true;
      _failure = null;
    });
    ConduitFailure? failure;
    PairingSession? s;
    try {
      s = await run();
    } on ConduitFailure catch (f) {
      failure = f;
    }
    // Cancelled meanwhile: the panel is gone or shows something else.
    if (!mounted || current != o) return;
    setState(() {
      _busy = false;
      if (s != null) _show(s);
      _failure = failure;
    });
    final stage = _session?.stage;
    if (stage == PairingStage.paired) {
      _env.messages.success('Paired with ${_session?.phoneLabel ?? o.deviceLabel ?? 'the phone'}');
      _next();
    } else if (stage == PairingStage.expired || failure?.code == FailureCode.notFound || failure?.code == FailureCode.pairingTimeout) {
      _expired();
    }
  }

  Future<void> _continue() async => _step(() => _env.api.startUsbPairing(current!.offerId));

  Future<void> _confirm() async {
    final s = _session;
    if (s != null) await _step(() => _env.api.confirmPairing(s.id));
  }

  bool get _saving => _busy && _session?.stage == PairingStage.confirmSas;

  Future<void> _cancel() async {
    final o = current;
    final s = _session;
    if (o == null || _saving) return;
    final started = s != null || _busy;
    _next();
    if (s == null) {
      await _env.messages.run(() => _env.api.declineUsbPair(o.offerId), done: started ? null : 'Nothing was paired');
    } else if (!s.isFinished) {
      await _env.messages.run(() => _env.api.cancelPairing(s.id));
    }
    if (started) _env.messages.show(const AppMessage('Pairing cancelled', hint: unpairHint), duration: const Duration(seconds: 12));
  }

  void _expired() {
    if (current == null || _saving) return;
    final s = _session;
    _next();
    if (s != null && !s.isFinished) unawaited(_env.api.cancelPairing(s.id).catchError((Object _) {}));
    _env.messages.show(
      AppMessage('USB pairing ran out of time. Unplug the phone and plug it in again to start over.', tone: MessageTone.warning, hint: s == null ? null : unpairHint),
      duration: Duration(seconds: s == null ? 6 : 12),
    );
  }

  @override
  Widget build(BuildContext context) {
    final o = current;
    return Stack(children: [
      Positioned.fill(child: ExcludeSemantics(excluding: o != null, child: widget.child)),
      if (o != null)
        Positioned.fill(
          child: CallbackShortcuts(
            bindings: {const SingleActivator(LogicalKeyboardKey.escape): _cancel},
            child: FocusScope(
              autofocus: true,
              child: Stack(children: [
                const ModalBarrier(dismissible: false, color: Color(0x66000000)),
                Center(
                  child: _OfferPanel(
                    key: ValueKey(o.offerId),
                    offer: o,
                    session: _session,
                    deadline: _deadline ?? _queue.first.$2,
                    busy: _busy,
                    saving: _saving,
                    failure: _failure?.code ?? (_session?.stage == PairingStage.failed ? _session?.failure ?? FailureCode.pairingFailed : null),
                    onContinue: _continue,
                    onConfirm: _confirm,
                    onCancel: _cancel,
                    onExpired: _expired,
                  ),
                ),
              ]),
            ),
          ),
        ),
    ]);
  }
}

class _OfferPanel extends StatelessWidget {
  const _OfferPanel({
    super.key,
    required this.offer,
    required this.session,
    required this.deadline,
    required this.busy,
    required this.saving,
    required this.failure,
    required this.onContinue,
    required this.onConfirm,
    required this.onCancel,
    required this.onExpired,
  });

  final UsbPairOffer offer;
  final PairingSession? session;
  final DateTime deadline;
  final bool busy;
  final bool saving;
  final FailureCode? failure;
  final VoidCallback onContinue;
  final VoidCallback onConfirm;
  final VoidCallback onCancel;
  final VoidCallback onExpired;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final name = session?.phoneLabel ?? offer.deviceLabel ?? 'A phone';
    final sas = session?.stage == PairingStage.confirmSas ? session?.sas : null;
    final f = failure;
    // A failed attempt is over: only Close is left.
    final over = session?.isFinished ?? false;
    return Semantics(
      scopesRoute: true,
      namesRoute: true,
      explicitChildNodes: true,
      label: 'USB pairing',
      child: Container(
        key: const Key('usb-offer-panel'),
        width: 440,
        margin: const EdgeInsets.all(16),
        padding: const EdgeInsets.all(24),
        // Opaque in both looks: the panel sits over content, and the code must read clearly.
        decoration: ShapeDecoration(color: p.surfaceContainerHigh, shape: lookShape(28)),
        child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          PanelHeader(icon: 'usb', title: sas == null ? 'Pair the phone on USB?' : 'Check the security code'),
          const SizedBox(height: 12),
          if (sas == null) ...[
            Text('$name is plugged in and has Conduit. Nothing was sent to it yet.', style: PixelType.bodyMedium.copyWith(color: p.onSurface)),
            const SizedBox(height: 12),
            const PixelBanner(message: replaceWarning),
          ] else ...[
            SasCode(sas),
            const SizedBox(height: 8),
            Text('Open Conduit on the phone to see its code. Click Codes match only if both are the same. If they are not, cancel: another device may be '
                'trying to pair. Until then nothing is saved or connected.', style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
          ],
          if (f != null) ...[const SizedBox(height: 12), PixelBanner(message: '${failureTitle(f)}. ${pairingHint(f)}', tone: BannerTone.error)],
          const SizedBox(height: 20),
          Row(children: [
            if (!over) ExpiryCountdown(key: ValueKey(deadline), deadline: deadline, onExpired: onExpired),
            const Spacer(),
            PixelPillButton(over ? 'Close' : 'Cancel', role: PillRole.surface, enabled: !saving, onPressed: onCancel),
            if (!over) ...[
              const SizedBox(width: 8),
              if (sas == null)
                PixelPillButton(busy ? 'Waiting for the phone…' : 'Continue', icon: 'link', role: PillRole.primary, enabled: !busy, onPressed: onContinue)
              else
                PixelPillButton(busy ? 'Saving…' : 'Codes match', icon: 'check', role: PillRole.primary, enabled: !busy, onPressed: onConfirm),
            ],
          ]),
        ]),
      ),
    );
  }
}
