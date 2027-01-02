// Small pieces the phone screens share: the host clock, pairing deadlines, the expiry countdown and dialogs.

import 'dart:async';

import 'package:flutter/widgets.dart' hide ClipboardStatus;
import 'package:material_ui/material_ui.dart' show Dialog, showDialog;

import '../../bridge/conduit_api.dart';
import '../../core/failure_copy.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../../ui/pixel/buttons.dart';
import '../../ui/pixel/surfaces.dart';

/// The clock pairing deadlines and "last seen" are read on. The contract gives absolute times on the host clock
/// but no host "now" (a contract gap); the real host runs on wall time. Tests point this at FakeConduitApi.now.
DateTime Function() hostClock = () => DateTime.now().toUtc();

/// How long the core keeps a pairing code, QR code or USB offer open (plan §9.6: two minutes).
const pairingWindow = Duration(seconds: 120);

/// When a pairing attempt or offer ends, on [hostClock]. If [expiresAt] is missing or the clocks clearly
/// disagree (the demo fake keeps its own clock), the documented two-minute window from now is used instead.
DateTime pairingDeadline(DateTime? expiresAt) {
  final now = hostClock();
  if (expiresAt == null) return now.add(pairingWindow);
  final left = expiresAt.difference(now);
  if (left < const Duration(seconds: -5) || left > const Duration(minutes: 15)) return now.add(pairingWindow);
  return expiresAt;
}

/// Shown before anything is sent to the phone, always next to a Cancel button.
const replaceWarning = 'A phone pairs with one computer at a time. If it is paired with another computer, this PC takes its place '
    'and the other computer loses access to the phone.';

/// After a cancel or a pairing that ended late: the phone may have saved this PC already.
const unpairHint = 'Nothing was saved on this PC. On the phone, open Conduit > Connect. If this PC is shown there, tap Unpair.';

/// What to do about a failed pairing, where the general hint would not fit.
String pairingHint(FailureCode c) => switch (c) {
      FailureCode.pairingFailed => 'The link or code may be used up or too old. Get a new one on the phone and try again.',
      FailureCode.phoneOffline => 'Plug in one phone with Conduit on it and allow USB debugging, or put both on the same Wi-Fi.',
      FailureCode.permissionDenied => 'Conduit is turned off or paused on the phone. Turn it on there, then try again.',
      FailureCode.unsupported => 'Update the Conduit app on the phone, then try again.',
      FailureCode.hostUnavailable => 'The pairing could not be saved on this PC. On the phone, open Conduit > Connect and tap Unpair, then pair again.',
      _ => failureHint(c),
    };

/// "1:58".
String formatCountdown(Duration d) {
  final s = d.isNegative ? 0 : d.inSeconds;
  return '${s ~/ 60}:${(s % 60).toString().padLeft(2, '0')}';
}

/// "Expires in 1:58", ticking once a second; [onExpired] runs once when it reaches zero.
class ExpiryCountdown extends StatefulWidget {
  const ExpiryCountdown({super.key, required this.deadline, this.onExpired, this.prefix = 'Expires in'});

  final DateTime deadline;
  final VoidCallback? onExpired;
  final String prefix;

  @override
  State<ExpiryCountdown> createState() => _ExpiryCountdownState();
}

class _ExpiryCountdownState extends State<ExpiryCountdown> {
  Timer? _timer;
  bool _fired = false;

  @override
  void initState() {
    super.initState();
    _timer = Timer.periodic(const Duration(seconds: 1), (_) => _tick());
  }

  void _tick() {
    if (!mounted) return;
    setState(() {});
    if (!_fired && !widget.deadline.isAfter(hostClock())) {
      _fired = true;
      widget.onExpired?.call();
    }
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final left = widget.deadline.difference(hostClock());
    final text = left > Duration.zero ? '${widget.prefix} ${formatCountdown(left)}' : 'Expired';
    return Semantics(
      liveRegion: false,
      label: text,
      child: ExcludeSemantics(
        child: Row(mainAxisSize: MainAxisSize.min, children: [
          PixelIcon('timer', size: 16, color: p.onSurfaceVariant),
          const SizedBox(width: 6),
          Text(text, style: PixelType.numeric(12).copyWith(color: p.onSurfaceVariant)),
        ]),
      ),
    );
  }
}

/// The security code, large and spaced, for comparing with the phone. Never logged, never kept.
class SasCode extends StatelessWidget {
  const SasCode(this.sas, {super.key});

  final String sas;

  @override
  Widget build(BuildContext context) {
    final digits = sas.replaceAll(RegExp(r'\s'), '');
    final spaced = digits.length == 6 ? '${digits.substring(0, 3)} ${digits.substring(3)}' : sas;
    return Semantics(
      label: 'Security code ${digits.split('').join(' ')}',
      child: ExcludeSemantics(
        child: Text(spaced, key: const Key('sas'), style: PixelType.numeric(34, weight: 600).copyWith(color: context.palette.primary, letterSpacing: 4)),
      ),
    );
  }
}

/// Header of a panel: badge, title, optional close button.
class PanelHeader extends StatelessWidget {
  const PanelHeader({super.key, required this.icon, required this.title, this.onClose, this.closeLabel = 'Close'});

  final String icon;
  final String title;
  final VoidCallback? onClose;
  final String closeLabel;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Row(children: [
      PixelCircularBadge(icon, size: 40, iconSize: 20, highlighted: true),
      const SizedBox(width: 12),
      Expanded(child: Semantics(header: true, child: Text(title, style: PixelType.titleLarge.copyWith(color: p.onSurface)))),
      if (onClose != null) PixelIconCircle('close', size: 32, iconSize: 18, color: p.surfaceContainerLow, tooltip: closeLabel, onPressed: onClose),
    ]);
  }
}

/// A plain modal card: title, message, then [actions] on the right. [body] goes under the message.
Future<T?> showPhonesDialog<T>(BuildContext context, {required String title, required String message, Widget? body, required List<Widget> Function(BuildContext ctx) actions}) {
  return showDialog<T>(
    context: context,
    builder: (ctx) {
      final p = ctx.palette;
      return Dialog(
        backgroundColor: p.surfaceContainerHigh,
        shape: RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(28)),
        child: SizedBox(
          width: 420,
          child: Padding(
            padding: const EdgeInsets.all(24),
            child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.stretch, children: [
              Semantics(header: true, child: Text(title, style: PixelType.titleLarge.copyWith(color: p.onSurface))),
              const SizedBox(height: 8),
              Text(message, style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
              if (body != null) ...[const SizedBox(height: 16), body],
              const SizedBox(height: 20),
              Wrap(alignment: WrapAlignment.end, spacing: 8, runSpacing: 8, children: actions(ctx)),
            ]),
          ),
        ),
      );
    },
  );
}
