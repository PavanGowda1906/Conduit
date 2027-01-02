// Port of PairingQRPanel.swift (QR) plus the Pair via Code flow, in one dialog.

import 'dart:async';

import 'package:flutter/widgets.dart';
import 'package:material_ui/material_ui.dart' show showDialog, Dialog, TextField, InputDecoration, InputBorder, DropdownButton, DropdownMenuItem;
import 'package:qr_flutter/qr_flutter.dart';

import '../../app/env.dart';
import '../../src/rust/api/pairing.dart' as pairing;
import '../../src/rust/api/types.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../pixel/buttons.dart';
import '../pixel/controls.dart';
import '../pixel/surfaces.dart';

enum _Mode { qr, code }

Future<void> showPairDialog(BuildContext context, {bool code = false}) {
  final env = AppEnv.read(context);
  return showDialog<void>(
    context: context,
    barrierDismissible: true,
    builder: (_) => AppEnvScope(env: env, child: _PairDialog(initial: code ? _Mode.code : _Mode.qr)),
  );
}

class _PairDialog extends StatefulWidget {
  const _PairDialog({required this.initial});

  final _Mode initial;

  @override
  State<_PairDialog> createState() => _PairDialogState();
}

class _PairDialogState extends State<_PairDialog> {
  late _Mode _mode = widget.initial;
  List<PairingNetwork> _networks = const [];
  PairingNetwork? _network;
  String? _uri;
  int _secondsLeft = 120;
  Timer? _countdown;
  int _generation = 0;
  String? _error;
  HeldPairing? _held;
  bool _confirmed = false;

  /// The attempt Rust knows; replaced with every new one.
  String _id = '';
  static int _count = 0;
  bool _copied = false;
  Timer? _stillConnecting;
  bool _showStillConnecting = false;

  // Code tab
  final _code = TextEditingController();
  List<UsbPhoneInfo> _phones = const [];
  String? _serial;
  bool _busy = false;

  @override
  void initState() {
    super.initState();
    _networks = pairing.pairingNetworks();
    _network = _networks.isEmpty ? null : _networks.first;
    if (_mode == _Mode.qr) _startQr();
    _refreshPhones();
  }

  @override
  void dispose() {
    _countdown?.cancel();
    _stillConnecting?.cancel();
    _cancelAttempt();
    _code.clear();
    _code.dispose();
    super.dispose();
  }

  /// Ends the attempt: Rust wipes a pairing that was not confirmed.
  void _cancelAttempt() {
    if (_id.isNotEmpty && !_confirmed) pairing.cancelPairing(id: _id);
    _id = '';
  }

  String _newAttempt() {
    _cancelAttempt();
    return _id = 'dialog-${DateTime.now().microsecondsSinceEpoch}-${++_count}';
  }

  Future<void> _startQr() async {
    final gen = ++_generation;
    _countdown?.cancel();
    setState(() {
      _uri = null;
      _error = null;
      _secondsLeft = 120;
    });
    final net = _network;
    if (net == null) {
      setState(() => _error = 'No active local network found. Connect this PC to Wi-Fi or Ethernet, or the phone’s hotspot.');
      return;
    }
    try {
      final id = _newAttempt();
      final uri = await pairing.startQrPairing(id: id, bindIp: net.ip);
      if (gen != _generation || !mounted) return;
      setState(() => _uri = uri);
      _countdown = Timer.periodic(const Duration(seconds: 1), (t) {
        if (!mounted) return;
        setState(() => _secondsLeft = (_secondsLeft - 1).clamp(0, 120));
        if (_secondsLeft == 0) t.cancel();
      });
      final held = await pairing.awaitQrPairing(id: id);
      if (gen != _generation || !mounted) return;
      _compare(held);
    } on BridgeError catch (e) {
      if (gen != _generation || !mounted) return;
      setState(() => _error = e.message);
    }
  }

  void _compare(HeldPairing held) {
    _countdown?.cancel();
    setState(() {
      _held = held;
      _error = null;
    });
  }

  /// "Codes match": only now Rust saves the pairing and connects.
  Future<void> _confirm() async {
    final env = AppEnv.read(context);
    setState(() => _busy = true);
    try {
      await pairing.confirmPairing(id: _id);
      _confirmed = true;
    } on BridgeError catch (e) {
      if (mounted) {
        setState(() {
          _busy = false;
          _held = null;
          _error = 'Not paired: ${e.message}. If the phone shows this PC, tap Unpair there.';
        });
      }
      return;
    }
    await env.tunnel.onPaired();
    if (!mounted) return;
    setState(() => _busy = false);
    _stillConnecting = Timer(const Duration(seconds: 20), () {
      if (mounted && !AppEnv.read(context).tunnel.isActive) setState(() => _showStillConnecting = true);
    });
  }

  Future<void> _refreshPhones() async {
    try {
      final phones = await pairing.listUsbPhones();
      if (!mounted) return;
      setState(() {
        _phones = phones;
        final withApp = phones.where((p) => p.hasCompanion).toList();
        if (_serial == null || !phones.any((p) => p.serial == _serial)) {
          _serial = withApp.length == 1 ? withApp.first.serial : null;
        }
      });
    } on BridgeError {
      // adb missing: the code tab explains it.
    }
  }

  Future<void> _pairWithCode() async {
    final code = _code.text.trim();
    PairingCodeInfo info;
    try {
      info = pairing.parsePairingCode(code: code);
    } on BridgeError catch (e) {
      setState(() => _error = 'Not a Conduit pairing code (${e.message})');
      return;
    }
    if (info.overUsb && _serial == null) {
      setState(() => _error = 'Choose the phone on USB first');
      return;
    }
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final held = await pairing.beginLinkPairing(id: _newAttempt(), code: code, usbSerial: info.overUsb ? _serial : null);
      _code.clear();
      if (mounted) _compare(held);
    } on BridgeError catch (e) {
      if (mounted) setState(() => _error = 'Pairing failed: ${e.message}');
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Dialog(
      backgroundColor: p.surfaceContainerHigh,
      shape: RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(28)),
      child: SizedBox(
        width: 440,
        child: Padding(
          padding: const EdgeInsets.all(24),
          child: _confirmed ? _success(context) : (_held != null ? _compareCodes(context) : _setup(context)),
        ),
      ),
    );
  }

  Widget _compareCodes(BuildContext context) {
    final p = context.palette;
    return Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
      Text('Do the codes match?', style: PixelType.titleLarge.copyWith(color: p.onSurface)),
      const SizedBox(height: 8),
      Text(_held!.sasCode, key: const Key('sas'), style: PixelType.numeric(28, weight: 600).copyWith(color: p.primary)),
      const SizedBox(height: 8),
      Text('${_held!.deviceName} must show the same code. Nothing is saved before you confirm. If you cancel, tap Unpair on the phone.',
          style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
      const SizedBox(height: 20),
      Row(mainAxisAlignment: MainAxisAlignment.end, children: [
        PixelPillButton('Cancel', role: PillRole.surface, enabled: !_busy, onPressed: () => Navigator.of(context).pop()),
        const SizedBox(width: 8),
        PixelPillButton('Codes match', role: PillRole.primary, enabled: !_busy, onPressed: _confirm),
      ]),
    ]);
  }

  Widget _success(BuildContext context) {
    final env = AppEnv.of(context);
    final p = context.palette;
    final o = _held!;
    final t = env.tunnel;
    return Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
      PixelCircularBadge('check_circle', size: 48, iconSize: 24, highlighted: true),
      const SizedBox(height: 16),
      Text('Paired with ${o.deviceName}', style: PixelType.titleLarge.copyWith(color: p.onSurface)),
      const SizedBox(height: 8),
      const SizedBox(height: 16),
      PixelStatusChip(
        t.isActive ? 'Connected · ${t.routeLabel}' : (_showStillConnecting ? 'Still connecting…' : t.stateLabel),
        tone: t.isActive ? ChipTone.positive : ChipTone.neutral,
      ),
      const SizedBox(height: 20),
      Align(alignment: Alignment.centerRight, child: PixelPillButton('Done', role: PillRole.primary, onPressed: () => Navigator.of(context).pop())),
    ]);
  }

  Widget _setup(BuildContext context) {
    final p = context.palette;
    return Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      Row(children: [
        const PixelCircularBadge('qr_code_2', size: 40, iconSize: 20, highlighted: true),
        const SizedBox(width: 12),
        Expanded(child: Text('Pair your phone', style: PixelType.titleLarge.copyWith(color: p.onSurface))),
        PixelIconCircle('close', size: 32, iconSize: 18, color: p.surfaceContainerLow, tooltip: 'Close', onPressed: () => Navigator.of(context).pop()),
      ]),
      const SizedBox(height: 16),
      PixelSegmentedButtons<_Mode>(
        options: _Mode.values,
        selected: _mode,
        label: (m) => m == _Mode.qr ? 'QR Code' : 'Pairing Code',
        height: 34,
        trackColor: p.surfaceContainerLow,
        onSelect: (m) {
          setState(() {
            _mode = m;
            _error = null;
          });
          if (m == _Mode.qr) {
            _startQr();
          } else {
            _generation++;
            _cancelAttempt();
          }
        },
      ),
      const SizedBox(height: 18),
      if (_mode == _Mode.qr) ..._qrBody(context) else ..._codeBody(context),
      if (_error != null) ...[
        const SizedBox(height: 14),
        PixelBanner(message: _error!, tone: BannerTone.error),
      ],
    ]);
  }

  List<Widget> _qrBody(BuildContext context) {
    final p = context.palette;
    return [
      Text('On the phone: Conduit > Connect > Pair with QR, then scan this code.', style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
      const SizedBox(height: 14),
      if (_networks.length > 1)
        DropdownButton<PairingNetwork>(
          isExpanded: true,
          value: _network,
          dropdownColor: p.surfaceContainerHigh,
          style: PixelType.labelMedium.copyWith(color: p.onSurface),
          items: [for (final n in _networks) DropdownMenuItem(value: n, child: Text(n.label))],
          onChanged: (n) {
            setState(() => _network = n);
            _startQr();
          },
        )
      else if (_network != null)
        PixelStatusChip(_network!.label, icon: 'wifi'),
      const SizedBox(height: 14),
      Center(
        child: Container(
          width: 260,
          height: 260,
          padding: const EdgeInsets.all(14),
          decoration: ShapeDecoration(color: const Color(0xFFFFFFFF), shape: RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(24))),
          child: _uri == null
              ? Center(child: Text(_error == null ? 'Preparing…' : '—', style: PixelType.bodyMedium.copyWith(color: const Color(0xFF444444))))
              : QrImageView(data: _uri!, version: QrVersions.auto, gapless: true, backgroundColor: const Color(0xFFFFFFFF)),
        ),
      ),
      const SizedBox(height: 14),
      Row(children: [
        PixelIcon('timer', size: 16, color: p.onSurfaceVariant),
        const SizedBox(width: 6),
        Text(_secondsLeft > 0 ? 'Expires in ${_secondsLeft}s' : 'Code expired', style: PixelType.numeric(12).copyWith(color: p.onSurfaceVariant)),
        const Spacer(),
        PixelPillButton(_copied ? 'Copied' : 'Copy Code', icon: _copied ? 'check' : 'content_copy', role: PillRole.surface, height: 32,
            enabled: _uri != null, onPressed: () async {
          await AppEnv.read(context).clipboard.copyConcealed(_uri!);
          setState(() => _copied = true);
          Timer(const Duration(milliseconds: 1600), () {
            if (mounted) setState(() => _copied = false);
          });
        }),
        const SizedBox(width: 8),
        PixelPillButton('Retry', icon: 'refresh', role: PillRole.tonal, height: 32, onPressed: _startQr),
      ]),
    ];
  }

  List<Widget> _codeBody(BuildContext context) {
    final p = context.palette;
    return [
      Text('On the phone: Conduit > Connect > More pairing options > Pair with code > Copy, then paste the code here. Codes for USB use the phone picked below.',
          style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
      const SizedBox(height: 14),
      Row(children: [
        Expanded(
          child: DropdownButton<String>(
            isExpanded: true,
            hint: Text(_phones.isEmpty ? 'No phone on USB' : 'Phone on USB', style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
            value: _serial,
            dropdownColor: p.surfaceContainerHigh,
            style: PixelType.labelMedium.copyWith(color: p.onSurface),
            items: [
              for (final ph in _phones)
                DropdownMenuItem(
                  value: ph.serial,
                  enabled: ph.hasCompanion,
                  child: Text(ph.hasCompanion ? '${ph.model} (${ph.serial})' : '${ph.model}: Conduit not installed'),
                ),
            ],
            onChanged: _busy ? null : (v) => setState(() => _serial = v),
          ),
        ),
        const SizedBox(width: 8),
        PixelIconCircle('refresh', size: 32, iconSize: 18, color: p.surfaceContainerLow, tooltip: 'Refresh', onPressed: _busy ? null : _refreshPhones),
      ]),
      const SizedBox(height: 12),
      Container(
        height: 40,
        padding: const EdgeInsets.symmetric(horizontal: 14),
        decoration: ShapeDecoration(color: p.surfaceContainerLow, shape: const StadiumBorder()),
        alignment: Alignment.centerLeft,
        child: TextField(
          key: const Key('code'),
          controller: _code,
          enabled: !_busy,
          autocorrect: false,
          enableSuggestions: false,
          style: PixelType.bodyMedium.copyWith(color: p.onSurface),
          decoration: InputDecoration(
            isCollapsed: true,
            border: InputBorder.none,
            hintText: 'conduit://pair?…',
            hintStyle: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant),
          ),
          onSubmitted: (_) => _pairWithCode(),
        ),
      ),
      const SizedBox(height: 14),
      Align(
        alignment: Alignment.centerRight,
        child: PixelPillButton(_busy ? 'Pairing…' : 'Pair', icon: 'key', role: PillRole.primary, enabled: !_busy, onPressed: _pairWithCode),
      ),
    ];
  }
}
