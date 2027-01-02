// Pairing a phone with the link it gives ("Pair with a code") or a QR code: first the question and the warning,
// then the exchange, then the security codes. Nothing is saved or connected before "Codes match". The link and
// the security code (SAS) live only in this widget's state while it is open: never logged, never persisted,
// cleared when the panel closes.

import 'dart:async';

import 'package:flutter/widgets.dart' hide ClipboardStatus;
import 'package:material_ui/material_ui.dart' show InputBorder, InputDecoration, TextField;
import 'package:qr_flutter/qr_flutter.dart';

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../../core/failure_copy.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../../ui/pixel/buttons.dart';
import '../../ui/pixel/surfaces.dart';
import 'phones_common.dart';

class PairingPanel extends StatefulWidget {
  const PairingPanel({super.key, required this.method, required this.onClose});

  /// [PairingMethod.code] or [PairingMethod.qr]. Zero-click USB offers use UsbOfferListener.
  final PairingMethod method;
  final VoidCallback onClose;

  @override
  State<PairingPanel> createState() => PairingPanelState();
}

class PairingPanelState extends State<PairingPanel> {
  late final ConduitEnv _env = context.envRead;
  StreamSubscription<PairingSession>? _sub;
  final Map<String, PairingSession> _seen = {};
  final _link = TextEditingController();
  PairingSession? session;
  DateTime? _deadline;
  ConduitFailure? _failure;
  String? _inputError;
  bool _busy = false;

  /// The pasted link was read: ask "Pair with this phone?".
  PairingLinkInfo? _asked;

  /// The phone may have saved this PC by now, so a cancel has to mention Unpair.
  bool _phoneReached = false;

  bool get _qr => widget.method == PairingMethod.qr;

  @override
  void initState() {
    super.initState();
    _sub = _env.api.pairing.listen(_onSession);
    // A scan of the QR code pairs at once, so its warning comes before there is a code.
    if (!_qr) _start();
  }

  @override
  void dispose() {
    _sub?.cancel();
    final s = session;
    if (s != null && !s.isFinished) unawaited(_env.api.cancelPairing(s.id).catchError((Object _) {}));
    _link.clear();
    _link.dispose();
    super.dispose();
  }

  void _onSession(PairingSession s) {
    _seen[s.id] = s;
    if (mounted && s.id == session?.id) setState(() => _show(s));
  }

  void _show(PairingSession s) {
    if (s.expiresAt != session?.expiresAt || _deadline == null) _deadline = pairingDeadline(s.expiresAt);
    session = s;
  }

  Future<void> _start() async {
    _link.clear();
    setState(() {
      _busy = true;
      _failure = null;
      _inputError = null;
      session = null;
      _deadline = null;
      _asked = null;
      _phoneReached = _qr;
    });
    try {
      final s = _qr ? await _env.api.startQrPairing() : await _env.api.startCodePairing();
      if (!mounted) return unawaited(_env.api.cancelPairing(s.id).catchError((Object _) {}));
      setState(() => _show(_seen[s.id] ?? s));
    } on ConduitFailure catch (f) {
      if (mounted) setState(() => _failure = f);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  static const _badLink = 'That is not a Conduit pairing link. Copy it again on the phone; it starts with conduit://pair.';

  /// Reads the pasted link; nothing is sent yet.
  Future<void> _read() async {
    if (_busy) return;
    if (_link.text.trim().isEmpty) return setState(() => _inputError = 'Paste the link from the phone first.');
    await _guard(() async {
      final info = await _env.api.readPairingLink(_link.text);
      if (mounted) setState(() => _asked = info);
    });
  }

  Future<void> _pair() async {
    final s = session;
    if (s == null || _busy) return;
    _phoneReached = true;
    final link = _link.text;
    _link.clear();
    await _guard(() async => _update(await _env.api.submitPairingCode(s.id, link)));
  }

  Future<void> _confirm() async {
    final s = session;
    if (s == null || _busy) return;
    await _guard(() async => _update(await _env.api.confirmPairing(s.id)));
  }

  void _update(PairingSession returned) {
    final streamed = _seen[returned.id];
    final next = streamed != null && streamed.stage.index > returned.stage.index ? streamed : returned;
    if (mounted && session?.id == next.id) setState(() => _show(next));
  }

  /// Runs one step; its failure is shown where the user is.
  Future<void> _guard(Future<void> Function() step) async {
    setState(() {
      _busy = true;
      _inputError = null;
      _failure = null;
    });
    try {
      await step();
    } on ConduitFailure catch (f) {
      if (!mounted) return;
      setState(() {
        if (f.code == FailureCode.invalidArgument) {
          _asked = null;
          _inputError = _badLink;
        } else if (f.code == FailureCode.pairingTimeout) {
          session = session?.copyWith(stage: PairingStage.expired, failure: f.code);
        } else {
          _failure = f;
        }
      });
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _cancel() async {
    final s = session;
    _link.clear();
    if (s != null && !s.isFinished) await _env.messages.run(() => _env.api.cancelPairing(s.id));
    if (!mounted) return;
    // Stays open when the phone has to hear about it too.
    if (s == null || !_phoneReached) return widget.onClose();
    final now = _seen[s.id] ?? s;
    setState(() => session = now.isFinished ? now : now.copyWith(stage: PairingStage.cancelled));
  }

  void _expiredLocally() {
    final s = session;
    if (s == null || s.isFinished || (_busy && s.stage == PairingStage.confirmSas)) return;
    // The host ends the attempt too; show it as expired now instead of a code that no longer works.
    setState(() => session = s.copyWith(stage: PairingStage.expired, failure: FailureCode.pairingTimeout));
    unawaited(_env.api.cancelPairing(s.id).catchError((Object _) {}));
  }

  @override
  Widget build(BuildContext context) {
    final s = session;
    final finished = s != null && s.isFinished;
    return Semantics(
      container: true,
      label: _qr ? 'Pair with a QR code' : 'Pair with a code',
      child: PixelCard(
        key: const Key('pairing-panel'),
        child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          PanelHeader(icon: _qr ? 'qr_code_2' : 'key', title: _qr ? 'Pair with a QR code' : 'Pair with a code', onClose: finished || s == null ? widget.onClose : _cancel, closeLabel: finished ? 'Close' : 'Cancel pairing'),
          const SizedBox(height: 16),
          ..._body(context),
        ]),
      ),
    );
  }

  List<Widget> _body(BuildContext context) {
    final p = context.palette;
    final s = session;
    final f = _failure;
    Text info(String t) => Text(t, style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant));
    if (f != null && s == null) {
      return [
        _Outcome(icon: 'error', tone: p.error, title: failureTitle(f.code), message: pairingHint(f.code)),
        const SizedBox(height: 16),
        _Buttons([
          PixelPillButton('Close', role: PillRole.surface, onPressed: widget.onClose),
          PixelPillButton('Try again', icon: 'refresh', role: PillRole.primary, onPressed: _start),
        ]),
      ];
    }
    if (s == null) {
      if (!_qr || _busy) return [info(_qr ? 'Making a QR code…' : 'One moment…')];
      return [
        const PixelBanner(message: replaceWarning),
        const SizedBox(height: 16),
        _Buttons([
          PixelPillButton('Cancel', role: PillRole.surface, onPressed: widget.onClose),
          PixelPillButton('Show the QR code', icon: 'qr_code_2', role: PillRole.primary, onPressed: _start),
        ]),
      ];
    }
    switch (s.stage) {
      case PairingStage.starting || PairingStage.awaitingPhone when !_qr:
        return [info('Waiting for the phone… Keep Conduit open on it.'), const SizedBox(height: 12), _cancelRow(s)];
      case PairingStage.starting || PairingStage.awaitingPhone:
        return _qrBody(context, s);
      case PairingStage.awaitingCode:
        return _asked == null ? _linkBody(context, s) : _askBody(context, s, _asked!);
      case PairingStage.confirmSas:
        return [
          Text('Check the security code', style: PixelType.titleMedium.copyWith(color: p.onSurface)),
          const SizedBox(height: 8),
          if (s.sas != null) SasCode(s.sas!),
          const SizedBox(height: 8),
          info('${s.phoneLabel ?? 'The phone'} shows a security code too. Click Codes match only if both are the same. If they are not, '
              'cancel: another device may be trying to pair. Until then this PC saves nothing and does not connect.'),
          if (_failure != null) ...[const SizedBox(height: 12), PixelBanner(message: '${failureTitle(_failure!.code)}. ${pairingHint(_failure!.code)}', tone: BannerTone.error)],
          const SizedBox(height: 16),
          Row(children: [
            if (_deadline != null) ExpiryCountdown(key: ValueKey(_deadline), deadline: _deadline!, onExpired: _expiredLocally),
            const Spacer(),
            PixelPillButton('Cancel', role: PillRole.surface, enabled: !_busy, onPressed: _cancel),
            const SizedBox(width: 8),
            PixelPillButton(_busy ? 'Saving…' : 'Codes match', icon: 'check', role: PillRole.primary, enabled: !_busy, onPressed: _confirm),
          ]),
        ];
      case PairingStage.paired:
        return [
          _Outcome(icon: 'check_circle', tone: p.primary, title: 'Paired with ${s.phoneLabel ?? 'your phone'}', message: 'Conduit connects to it now. It is the phone in use.'),
          const SizedBox(height: 16),
          _Buttons([PixelPillButton('Done', role: PillRole.primary, onPressed: widget.onClose)]),
        ];
      case PairingStage.failed:
        final code = s.failure ?? FailureCode.pairingFailed;
        return [
          _Outcome(icon: 'error', tone: p.error, title: failureTitle(code), message: pairingHint(code)),
          const SizedBox(height: 16),
          _Buttons([
            PixelPillButton('Close', role: PillRole.surface, onPressed: widget.onClose),
            PixelPillButton('Start again', icon: 'refresh', role: PillRole.primary, onPressed: _start),
          ]),
        ];
      case PairingStage.expired:
        return [
          _Outcome(icon: 'timer', tone: p.error, title: s.sas != null ? 'Time ran out' : (_qr ? 'The QR code expired' : 'The link expired'), message: s.sas != null ? unpairHint : failureHint(FailureCode.pairingTimeout)),
          const SizedBox(height: 16),
          _Buttons([
            PixelPillButton('Close', role: PillRole.surface, onPressed: widget.onClose),
            PixelPillButton('Start again', icon: 'refresh', role: PillRole.primary, onPressed: _start),
          ]),
        ];
      case PairingStage.cancelled:
        return [
          _Outcome(icon: 'info', tone: p.onSurfaceVariant, title: 'Pairing cancelled', message: _phoneReached ? unpairHint : 'Nothing was paired. Start again whenever you are ready.'),
          const SizedBox(height: 16),
          _Buttons([
            PixelPillButton('Close', role: PillRole.surface, onPressed: widget.onClose),
            PixelPillButton('Start again', icon: 'refresh', role: PillRole.primary, onPressed: _start),
          ]),
        ];
    }
  }

  Widget _cancelRow(PairingSession s) => Row(children: [
        if (_deadline != null) ExpiryCountdown(key: ValueKey(_deadline), deadline: _deadline!, onExpired: _expiredLocally),
        const Spacer(),
        PixelPillButton('Cancel', role: PillRole.surface, onPressed: _cancel),
      ]);

  /// The paste box for the phone's link.
  List<Widget> _linkBody(BuildContext context, PairingSession s) {
    final p = context.palette;
    final err = _inputError;
    return [
      Text('On the phone, open Conduit > Connect > More pairing options > Pair with code and tap Copy. Bring the link to this PC and paste it here.',
          style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
      const SizedBox(height: 16),
      Row(children: [
        Expanded(
          child: Container(
            height: 44,
            padding: const EdgeInsets.symmetric(horizontal: 18),
            alignment: Alignment.centerLeft,
            decoration: ShapeDecoration(
              color: p.surfaceContainerLow,
              shape: StadiumBorder(side: BorderSide(color: err != null ? p.error : p.outlineVariant)),
            ),
            child: Semantics(
              label: 'Pairing link',
              textField: true,
              child: TextField(
                key: const Key('pairing-link-field'),
                controller: _link,
                enabled: !_busy,
                autofocus: true,
                autocorrect: false,
                enableSuggestions: false,
                style: PixelType.bodyMedium.copyWith(color: p.onSurface),
                cursorColor: p.primary,
                decoration: InputDecoration(
                  isCollapsed: true,
                  border: InputBorder.none,
                  hintText: 'conduit://pair?…',
                  hintStyle: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant.withValues(alpha: 0.6)),
                ),
                onChanged: (_) {
                  if (_inputError != null) setState(() => _inputError = null);
                },
                onSubmitted: (_) => _read(),
              ),
            ),
          ),
        ),
        const SizedBox(width: 12),
        PixelPillButton('Continue', icon: 'arrow_forward', role: PillRole.primary, enabled: !_busy, onPressed: _read),
      ]),
      if (err != null) ...[
        const SizedBox(height: 8),
        Semantics(liveRegion: true, child: Text(err, key: const Key('pairing-input-error'), style: PixelType.labelMedium.copyWith(color: p.error))),
      ],
      if (_failure != null) ...[const SizedBox(height: 12), PixelBanner(message: '${failureTitle(_failure!.code)}. ${pairingHint(_failure!.code)}', tone: BannerTone.error)],
      const SizedBox(height: 16),
      Text('The link works once and only for two minutes. Conduit never keeps it. Treat it like a password.', style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
      const SizedBox(height: 12),
      _cancelRow(s),
    ];
  }

  /// The question before anything is sent to the phone.
  List<Widget> _askBody(BuildContext context, PairingSession s, PairingLinkInfo info) {
    final p = context.palette;
    return [
      Text('Pair with this phone?', style: PixelType.titleMedium.copyWith(color: p.onSurface)),
      const SizedBox(height: 4),
      Text(info.phoneLabel, key: const Key('pairing-phone-name'), maxLines: 2, overflow: TextOverflow.ellipsis, style: PixelType.titleLarge.copyWith(color: p.primary)),
      const SizedBox(height: 4),
      Text(info.overUsb ? 'The link works over the USB cable, so the phone has to be plugged in.' : 'The link works over the Wi-Fi both are on.',
          style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
      const SizedBox(height: 12),
      const PixelBanner(message: replaceWarning),
      const SizedBox(height: 16),
      Row(children: [
        if (_deadline != null) ExpiryCountdown(key: ValueKey(_deadline), deadline: _deadline!, onExpired: _expiredLocally),
        const Spacer(),
        PixelPillButton('Cancel', role: PillRole.surface, onPressed: _cancel),
        const SizedBox(width: 8),
        PixelPillButton(_busy ? 'Pairing…' : 'Pair', icon: 'link', role: PillRole.primary, enabled: !_busy, onPressed: _pair),
      ]),
    ];
  }

  List<Widget> _qrBody(BuildContext context, PairingSession s) {
    final p = context.palette;
    final png = s.qrPng;
    final payload = s.qrPayload;
    return [
      Text('On the phone, open Conduit > Connect > Scan QR code and point the camera at this code.', style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
      const SizedBox(height: 16),
      Center(
        child: Semantics(
          image: true,
          label: 'Pairing QR code',
          child: Container(
            key: const Key('pairing-qr'),
            width: 232,
            height: 232,
            padding: const EdgeInsets.all(14),
            // A QR code needs dark modules on white in both looks and both modes.
            decoration: ShapeDecoration(color: const Color(0xFFFFFFFF), shape: RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(24))),
            child: png != null
                ? Image.memory(png, filterQuality: FilterQuality.none)
                : payload != null
                    ? QrImageView(data: payload, version: QrVersions.auto, gapless: true, backgroundColor: const Color(0xFFFFFFFF), padding: EdgeInsets.zero)
                    : Center(child: Text('No QR code yet', style: PixelType.bodyMedium.copyWith(color: const Color(0xFF444444)))),
          ),
        ),
      ),
      const SizedBox(height: 16),
      Text('Anyone who scans this code in the next two minutes can pair, so only show it to your own phone.', style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
      const SizedBox(height: 12),
      _cancelRow(s),
    ];
  }
}

class _Outcome extends StatelessWidget {
  const _Outcome({required this.icon, required this.tone, required this.title, required this.message});

  final String icon;
  final Color tone;
  final String title;
  final String message;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Semantics(
      liveRegion: true,
      child: Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
        PixelCircularBadge(icon, size: 40, iconSize: 20, highlighted: true, iconColor: tone),
        const SizedBox(width: 14),
        Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text(title, style: PixelType.titleMedium.copyWith(color: p.onSurface)),
            if (message.isNotEmpty) ...[const SizedBox(height: 2), Text(message, style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant))],
          ]),
        ),
      ]),
    );
  }
}

class _Buttons extends StatelessWidget {
  const _Buttons(this.children);

  final List<Widget> children;

  @override
  Widget build(BuildContext context) => Wrap(alignment: WrapAlignment.end, spacing: 8, runSpacing: 8, children: children);
}
