// Port of HandoffController.swift (PC -> phone): Send to Phone links and files.

import 'dart:io';
import 'dart:math';

import 'package:flutter/foundation.dart';

import '../src/rust/api/files.dart' as rf;
import '../src/rust/api/handoff.dart' as rh;
import '../src/rust/api/types.dart';

/// http/https with a host, no whitespace/control characters, at most 2048 bytes.
Uri? validatedLink(String raw) {
  final t = raw.trim();
  if (t.isEmpty || t.length > 2048) return null;
  if (t.runes.any((r) => r <= 0x20 || r == 0x7F || (r >= 0x80 && r <= 0x9F))) return null;
  final u = Uri.tryParse(t);
  if (u == null || !(u.scheme == 'http' || u.scheme == 'https') || u.host.isEmpty) return null;
  return u;
}

/// One safe path component: no directories, control characters or leading dots; <= 180 bytes.
String sanitizeFileName(String raw, {String fallback = 'Shared File'}) {
  var name = raw.replaceAll('\\', '/').split('/').where((s) => s.isNotEmpty).lastOrNull ?? '';
  name = String.fromCharCodes(name.runes.where((r) => r >= 0x20 && r != 0x7F)).trim();
  while (name.startsWith('.')) {
    name = name.substring(1);
  }
  if (name.isEmpty || name == '..') return fallback;
  if (name.length > 180) {
    final dot = name.lastIndexOf('.');
    final ext = dot > 0 ? name.substring(dot) : '';
    name = name.substring(0, 180 - ext.length) + ext;
  }
  return name;
}

class HandoffController extends ChangeNotifier {
  String statusLine = '';
  bool isSending = false;
  bool connected = false;

  static const maxFileBytes = 4 * 1024 * 1024 * 1024;

  void _status(String s) {
    statusLine = s;
    notifyListeners();
  }

  Future<bool> sendUrl(String raw) async {
    final url = validatedLink(raw);
    if (url == null) {
      _status('Only http and https links can be sent to the phone');
      return false;
    }
    if (!connected) {
      _status('Connect your phone first');
      return false;
    }
    isSending = true;
    _status('Sending link…');
    try {
      await rh.handoffOpenUrl(url: url.toString());
      _status('Link sent. Tap the notification on your phone to open it');
      return true;
    } on BridgeError catch (e) {
      _status(_message(e));
      return false;
    } finally {
      isSending = false;
      notifyListeners();
    }
  }

  Future<bool> sendFile(String localPath) async {
    final f = File(localPath);
    if (!f.existsSync()) {
      _status('Only single files can be sent');
      return false;
    }
    if (f.lengthSync() > maxFileBytes) {
      _status('File is too large to send');
      return false;
    }
    if (!connected) {
      _status('Connect your phone first');
      return false;
    }
    final base = sanitizeFileName(localPath.split(RegExp(r'[\\/]')).last);
    isSending = true;
    _status('Sending file…');
    try {
      // Both fail harmlessly when the folders already exist.
      try {
        await rf.mkdir(path: '/Download');
      } on BridgeError {/* exists */}
      try {
        await rf.mkdir(path: '/Download/Conduit');
      } on BridgeError {/* exists */}
      String? remote;
      var candidate = base;
      for (var attempt = 0; attempt < 4 && remote == null; attempt++) {
        final path = '/Download/Conduit/$candidate';
        try {
          await rf.upload(localPath: localPath, remotePath: path, overwrite: false);
          remote = path;
        } on BridgeError catch (e) {
          if (e.kind != ErrorKind.conflict || attempt == 3) rethrow;
          // Never replace a file already on the phone: add a short random suffix.
          final tag = Random().nextInt(0xFFFF).toRadixString(16);
          final dot = base.lastIndexOf('.');
          candidate = dot > 0 ? '${base.substring(0, dot)}-$tag${base.substring(dot)}' : '$base-$tag';
        }
      }
      try {
        await rh.handoffOpenFile(vfsPath: remote!);
        _status('Sent. Tap the notification on your phone to open it');
      } on BridgeError catch (e) {
        _status('Saved to Download/Conduit on the phone. ${_message(e)}');
      }
      return true;
    } on BridgeError catch (e) {
      _status(_message(e));
      return false;
    } finally {
      isSending = false;
      notifyListeners();
    }
  }

  static String _message(BridgeError e) => switch (e.kind) {
        ErrorKind.notConnected => 'Phone not connected',
        ErrorKind.conflict => 'A file with that name already exists on the phone',
        ErrorKind.remote when e.status == 404 => 'Update the Conduit app on the phone',
        _ => e.message,
      };
}
