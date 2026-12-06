// The app side of floating toasts: starts the toast-host process on demand, forwards toasts and
// performs the actions its buttons ask for. Data crosses the pipe in memory only.

import 'dart:async';
import 'dart:convert';
import 'dart:io';

import '../app/env.dart';
import '../app/notification_store.dart';
import '../src/rust/api/notifications.dart' as rn;
import '../src/rust/api/phone_apps.dart' as apps;
import '../src/rust/api/types.dart';
import '../theme/palette.dart';
import 'toast_protocol.dart';

class ToastProcess implements ToastPresenter {
  ToastProcess(this.env, this.palette);

  final AppEnv env;
  PixelPalette Function() palette;

  /// Handoff panel button presses / closes, by panel id.
  final Map<String, void Function(String button)> _panelHandlers = {};

  void showPanel(String id, Map<String, dynamic> spec, void Function(String button) onButton) {
    _panelHandlers[id] = onButton;
    _write({'type': 'panel', 'id': id, 'spec': spec});
  }

  void updatePanel(String id, {Map<String, dynamic> spec = const {}, String? status, bool setStatus = false, int? timeoutMs}) {
    _write({'type': 'panelUpdate', 'id': id, 'spec': spec, if (setStatus || status != null) 'status': status, 'timeoutMs': timeoutMs});
  }

  void closePanel(String id) {
    _panelHandlers.remove(id);
    if (_proc != null) _write({'type': 'panelClose', 'id': id});
  }
  Process? _proc;
  Future<Process?>? _starting;
  PixelPalette? _sentPalette;

  Future<Process?> _ensure() {
    final p = _proc;
    if (p != null) return Future.value(p);
    return _starting ??= () async {
      try {
        final proc = await Process.start(Platform.resolvedExecutable, const ['--toast-host']);
        _proc = proc;
        _sentPalette = null;
        proc.stderr.drain<void>();
        proc.stdout.transform(utf8.decoder).transform(const LineSplitter()).listen(_onLine);
        proc.exitCode.then((_) {
          if (identical(_proc, proc)) _proc = null;
        });
        return proc;
      } on ProcessException {
        return null;
      } finally {
        _starting = null;
      }
    }();
  }

  Future<void> _write(Map<String, dynamic> m) async {
    final p = await _ensure();
    if (p == null) return;
    final pal = palette();
    if (_sentPalette != pal) {
      _sentPalette = pal;
      p.stdin.write(encodeLine({'type': 'palette', 'palette': paletteToJson(pal)}));
    }
    p.stdin.write(encodeLine(m));
  }

  @override
  void show(rn.Notif item) => _write({'type': 'show', 'item': notifToJson(item)});

  @override
  void dismiss(String key) {
    if (_proc != null) _write({'type': 'dismiss', 'key': key});
  }

  @override
  void dismissAll() {
    if (_proc != null) _write({'type': 'dismissAll'});
  }

  void _status(String key, String? text, {bool error = false, int? closeAfterMs, bool replied = false}) =>
      _write({'type': 'status', 'key': key, 'text': text, 'error': error, 'closeAfterMs': closeAfterMs, 'replied': replied});

  Future<void> _onLine(String line) async {
    final Map<String, dynamic> m;
    try {
      m = jsonDecode(line) as Map<String, dynamic>;
    } catch (_) {
      return;
    }
    if (m['type'] == 'panelAction') {
      _panelHandlers[m['id'] as String]?.call(m['button'] as String);
      return;
    }
    if (m['type'] == 'panelClosed') {
      _panelHandlers.remove(m['id'] as String)?.call('closed');
      return;
    }
    if (m['type'] != 'action') return;
    final key = m['key'] as String;
    final n = env.notifications;
    switch (m['action']) {
      case 'copy':
        final otp = m['otp'] as String?;
        if (otp != null) await env.clipboard.copyConcealed(otp);
        _status(key, 'Code copied', closeAfterMs: 2000);
      case 'reply':
        final err = await n.reply(key, m['text'] as String);
        err == null ? _status(key, 'Sent', closeAfterMs: 800, replied: true) : _status(key, err, error: true);
      case 'invoke':
        final err = await n.action(key, m['index'] as int);
        err == null ? dismiss(key) : _status(key, err, error: true);
      case 'open':
        try {
          await apps.openAppOnPhone(pkg: m['package'] as String);
          _status(key, null, closeAfterMs: 500);
        } on BridgeError catch (e) {
          _status(key, e.message, error: true);
        }
      case 'dismiss':
        final err = await n.dismiss(key);
        if (err != null) _status(key, err, error: true);
    }
  }
}

