// The app side of the PC Mode host: starts `<this exe> --pcmode-host` while a PC Mode session
// runs, sends it the taskbar state and geometry, and hands its clicks back as actions. The same
// pattern as the toast host (lib/toasts/toast_process.dart). Data crosses the pipe in memory only.

import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'pcmode_protocol.dart';

class PcModeHostProcess {
  PcModeHostProcess({required this.onMessage, this.spawn});

  /// Every message from the host (`ready`, `action`, `dismissed`).
  final void Function(Map<String, Object?> message) onMessage;

  /// Tests inject a fake; null spawns this executable with `--pcmode-host`.
  final Future<Process> Function()? spawn;

  Process? _proc;
  Future<Process?>? _starting;
  String? _lastState;
  String? _lastGeometry;
  String? _iconDir;

  /// The host's process id once it runs (for the PC Mode shortcut scope and focus checks).
  int? get pid => _proc?.pid;
  bool get isRunning => _proc != null;

  Future<Process?> _ensure() {
    final p = _proc;
    if (p != null) return Future.value(p);
    return _starting ??= () async {
      try {
        final proc = await (spawn ?? () => Process.start(Platform.resolvedExecutable, const ['--pcmode-host']))();
        _proc = proc;
        _lastState = null;
        _lastGeometry = null;
        proc.stderr.drain<void>();
        proc.stdout.transform(utf8.decoder).transform(const LineSplitter()).listen((line) {
          final m = decodeHostLine(line);
          if (m != null) onMessage(m);
        });
        proc.exitCode.then((_) {
          if (identical(_proc, proc)) _proc = null;
        });
        if (_iconDir != null) proc.stdin.write(encodeHostLine({'type': 'iconDir', 'path': _iconDir}));
        return proc;
      } on ProcessException {
        return null;
      } finally {
        _starting = null;
      }
    }();
  }

  Future<void> _write(Map<String, Object?> m) async {
    final p = await _ensure();
    p?.stdin.write(encodeHostLine(m));
  }

  /// Starts the host (idempotent).
  Future<void> start() async => _ensure();

  /// Where the on-disk app icon cache lives (`<appDataDir>/AppIcons/<device>`).
  void setIconDir(String? path) {
    if (path == _iconDir) return;
    _iconDir = path;
    if (_proc != null && path != null) _write({'type': 'iconDir', 'path': path});
  }

  /// Sends the state when it changed since the last send.
  void sendState(PcModeHostState state) {
    final json = jsonEncode(state.toJson());
    if (json == _lastState) return;
    _lastState = json;
    _write({'type': 'state', 'state': state.toJson()});
  }

  void sendGeometry(PcModeHostGeometry g) {
    final json = jsonEncode(g.toJson());
    if (json == _lastGeometry) return;
    _lastGeometry = json;
    _write({'type': 'geometry', 'geometry': g.toJson()});
  }

  void showToast(String message) => _write({'type': 'toast', 'message': message});

  /// Asks the host (which is in front after a click) to give the keyboard back to `hwnd`.
  void focusWindow(int hwnd) {
    if (_proc != null) _write({'type': 'focus', 'hwnd': hwnd});
  }

  /// Ends the host (PC Mode stopped).
  void stop() {
    final p = _proc;
    _proc = null;
    _lastState = null;
    _lastGeometry = null;
    if (p == null) return;
    try {
      p.stdin.write(encodeHostLine({'type': 'quit'}));
      p.stdin.close();
    } catch (_) {}
    Future<void>.delayed(const Duration(seconds: 2), () => p.kill());
  }
}
