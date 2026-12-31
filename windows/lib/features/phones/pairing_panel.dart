// Pairing a phone with a code or a QR code. The code and the security code (SAS) live only in this widget's
// state while it is open: never logged, never persisted, cleared when the panel closes.

import 'dart:async';

import 'package:flutter/services.dart' show FilteringTextInputFormatter, LengthLimitingTextInputFormatter;
import 'package:flutter/widgets.dart' hide ClipboardStatus;
import 'package:material_ui/material_ui.dart' show InputBorder, InputDecoration, TextField, TextInputType;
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
  final _code = TextEditingController();
  PairingSession? session;
  DateTime? _deadline;
  ConduitFailure? _failure;
  String? _inputError;
  bool _busy = false;

  bool get _qr => widget.method == PairingMethod.qr;

  @override
  void initState() {
    super.initState();
    _sub = _env.api.pairing.listen(_onSession);
    _start();
  }

  @override
  void dispose() {
    _sub?.cancel();
    final s = session;
    if (s != null && !s.isFinished) unawaited(_env.api.cancelPairing(s.id).catchError((Object _) {}));
    _code.clear();
    _code.dispose();
    super.dispose();
  }

  void _onSession(PairingSession s) {
    _seen[s.id] = s;
    if (mounted && s.id == session?.id) setState(() => session = s);
  }

  Future<void> _start() async {
    _code.clear();
    setState(() {
      _busy = true;
      _failure = null;
      _inputError = null;
      session = null;
    });
    try {
      final s = _qr ? await _env.api.startQrPairing() : await _env.api.startCodePairing();
      if (!mounted) return unawaited(_env.api.cancelPairing(s.id).catchError((Object _) {}));
      setState(() {
        session = _seen[s.id] ?? s;
        _deadline = pairingDeadline(s.expiresAt);
      });
    } on ConduitFailure catch (f) {
      if (mounted) setState(() => _failure = f);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _submit() async {
    final s = session;
    if (s == null || _busy) return;
    final code = _code.text;
    if (!RegExp(r'^\d{6}$').hasMatch(code)) {
      setState(() => _inputError = 'Enter all 6 digits the phone shows.');
      return;
    }
    setState(() {
      _busy = true;
      _inputError = null;
      _failure = null;
    });
    try {
      final next = await _env.api.submitPairingCode(s.id, code);
      _code.clear();
      if (mounted) setState(() => session = _newer(_seen[next.id], next));
    } on ConduitFailure catch (f) {
      if (!mounted) return;
      setState(() {
        if (f.code == FailureCode.invalidArgument) {
          _inputError = 'Enter all 6 digits the phone shows.';
        } else if (f.code == FailureCode.pairingTimeout) {
          session = s.copyWith(stage: PairingStage.expired, failure: FailureCode.pairingTimeout);
        } else {
          _failure = f;
        }
      });
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  static PairingSession _newer(PairingSession? streamed, PairingSession returned) =>
      streamed != null && streamed.stage.index > returned.stage.index ? streamed : returned;

  Future<void> _cancel() async {
    final s = session;
    if (s != null && !s.isFinished) await _env.messages.run(() => _env.api.cancelPairing(s.id));
    _code.clear();
    widget.onClose();
  }

  void _expiredLocally() {
    final s = session;
    if (s == null || s.isFinished) return;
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
        _Outcome(icon: 'error', tone: p.error, title: failureTitle(f.code), message: failureHint(f.code)),
        const SizedBox(height: 16),
        _Buttons([
          PixelPillButton('Close', role: PillRole.surface, onPressed: widget.onClose),
          PixelPillButton('Try again', icon: 'refresh', role: PillRole.primary, onPressed: _start),
        ]),
      ];
    }
    if (s == null) return [info(_qr ? 'Making a QR code…' : 'Asking the phone for a code…')];
    switch (s.stage) {
      case PairingStage.starting || PairingStage.awaitingPhone when !_qr:
        return [info('Waiting for the phone… Keep Conduit open on it.'), const SizedBox(height: 12), _cancelRow(s)];
      case PairingStage.starting || PairingStage.awaitingPhone:
        return _qrBody(context, s);
      case PairingStage.awaitingCode:
        return _codeBody(context, s);
      case PairingStage.confirmSas:
        return [
          Text('Check the security code', style: PixelType.titleMedium.copyWith(color: p.onSurface)),
          const SizedBox(height: 8),
          if (s.sas != null) SasCode(s.sas!),
          const SizedBox(height: 8),
          info('The phone shows a security code too. If both match, confirm on the phone. If they do not match, cancel: '
              'another device may be trying to pair.'),
          const SizedBox(height: 16),
          _Buttons([PixelPillButton('They don\'t match', icon: 'close', role: PillRole.destructive, onPressed: _cancel)]),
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
          _Outcome(icon: 'error', tone: p.error, title: failureTitle(code), message: failureHint(code)),
          const SizedBox(height: 16),
          _Buttons([
            PixelPillButton('Close', role: PillRole.surface, onPressed: widget.onClose),
            PixelPillButton('Start again', icon: 'refresh', role: PillRole.primary, onPressed: _start),
          ]),
        ];
      case PairingStage.expired:
        return [
          _Outcome(icon: 'timer', tone: p.error, title: _qr ? 'The QR code expired' : 'The code expired', message: failureHint(FailureCode.pairingTimeout)),
          const SizedBox(height: 16),
          _Buttons([
            PixelPillButton('Close', role: PillRole.surface, onPressed: widget.onClose),
            PixelPillButton('Start again', icon: 'refresh', role: PillRole.primary, onPressed: _start),
          ]),
        ];
      case PairingStage.cancelled:
        return [
          _Outcome(icon: 'info', tone: p.onSurfaceVariant, title: 'Pairing cancelled', message: 'Nothing was paired. Start again whenever you are ready.'),
          const SizedBox(height: 16),
          _Buttons([
            PixelPillButton('Close', role: PillRole.surface, onPressed: widget.onClose),
            PixelPillButton('Start again', icon: 'refresh', role: PillRole.primary, onPressed: _start),
          ]),
        ];
    }
  }

  Widget _cancelRow(PairingSession s) => Row(children: [
        if (_deadline != null) ExpiryCountdown(deadline: _deadline!, onExpired: _expiredLocally),
        const Spacer(),
        PixelPillButton('Cancel', role: PillRole.surface, onPressed: _cancel),
      ]);

  List<Widget> _codeBody(BuildContext context, PairingSession s) {
    final p = context.palette;
    final err = _inputError;
    return [
      Text('On the phone, open Conduit > Connect > Pair with code. Type the 6-digit code it shows.', style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
      const SizedBox(height: 16),
      Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Container(
          width: 220,
          height: 52,
          padding: const EdgeInsets.symmetric(horizontal: 18),
          alignment: Alignment.centerLeft,
          decoration: ShapeDecoration(
            color: p.surfaceContainerLow,
            shape: StadiumBorder(side: BorderSide(color: err != null ? p.error : p.outlineVariant)),
          ),
          child: Semantics(
            label: 'Pairing code, 6 digits',
            textField: true,
            child: TextField(
              key: const Key('pairing-code-field'),
              controller: _code,
              enabled: !_busy,
              autofocus: true,
              autocorrect: false,
              enableSuggestions: false,
              keyboardType: TextInputType.number,
              inputFormatters: [FilteringTextInputFormatter.digitsOnly, LengthLimitingTextInputFormatter(6)],
              style: PixelType.numeric(22, weight: 600).copyWith(color: p.onSurface, letterSpacing: 6),
              cursorColor: p.primary,
              decoration: InputDecoration(
                isCollapsed: true,
                border: InputBorder.none,
                hintText: '000000',
                hintStyle: PixelType.numeric(22, weight: 600).copyWith(color: p.onSurfaceVariant.withValues(alpha: 0.4), letterSpacing: 6),
              ),
              onChanged: (_) {
                if (_inputError != null) setState(() => _inputError = null);
              },
              onSubmitted: (_) => _submit(),
            ),
          ),
        ),
        const SizedBox(width: 12),
        Padding(
          padding: const EdgeInsets.only(top: 7),
          child: PixelPillButton(_busy ? 'Pairing…' : 'Pair', icon: 'link', role: PillRole.primary, enabled: !_busy, onPressed: _submit),
        ),
      ]),
      if (err != null) ...[
        const SizedBox(height: 8),
        Semantics(liveRegion: true, child: Text(err, key: const Key('pairing-input-error'), style: PixelType.labelMedium.copyWith(color: p.error))),
      ],
      if (_failure != null) ...[const SizedBox(height: 12), PixelBanner(message: '${failureTitle(_failure!.code)}. ${failureHint(_failure!.code)}', tone: BannerTone.error)],
      const SizedBox(height: 16),
      Text('The code works once and only for two minutes. Conduit never keeps it.', style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
      const SizedBox(height: 12),
      _cancelRow(s),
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
