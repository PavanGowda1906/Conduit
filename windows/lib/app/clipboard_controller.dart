// Port of ClipboardController.swift (text): auto-sync both ways, manual Push / Pull.
// Clipboard contents stay in memory only: never logged, never in status text.

import 'dart:async';
import 'dart:convert';
import 'dart:ui' as ui;

import 'package:crypto/crypto.dart' show sha256;
import 'package:flutter/foundation.dart';

import '../src/rust/api/device.dart' as dev;
import '../src/rust/api/pc_clipboard.dart' as pc;
import '../src/rust/api/types.dart';
import 'settings_store.dart';

class ClipboardController extends ChangeNotifier {
  ClipboardController(this.settings);

  final SettingsStore settings;
  String statusLine = '';
  bool isConnected = false;

  StreamSubscription<dev.ClipPush>? _sub;
  Timer? _poll;
  BigInt? _handledToken;
  String? _lastSentHash;
  BigInt? _ownWriteToken;
  String? _ownWriteHash;

  static const maxTextBytes = 256 * 1024;
  static const maxImageBytes = 8 * 1024 * 1024;

  static String _hashBytes(List<int> b) => sha256.convert(b).toString();

  /// This PC's clipboard image as PNG (encoded by the engine), or null.
  static Future<Uint8List?> _localImagePng() async {
    final img = await pc.pcClipGetImage();
    if (img == null) return null;
    final buffer = await ui.ImmutableBuffer.fromUint8List(Uint8List.fromList(img.rgba));
    final desc = ui.ImageDescriptor.raw(buffer, width: img.width, height: img.height, pixelFormat: ui.PixelFormat.rgba8888);
    final codec = await desc.instantiateCodec();
    final frame = await codec.getNextFrame();
    final png = await frame.image.toByteData(format: ui.ImageByteFormat.png);
    frame.image.dispose();
    return png?.buffer.asUint8List();
  }

  /// A PNG/JPEG Conduit made (PC Mode / phone screenshots) to this PC's clipboard; Auto-Sync does
  /// not send it back to the phone. Bytes stay in memory.
  Future<bool> copyImage(Uint8List encoded) => _writeLocalImage(encoded);

  /// Decodes PNG/JPEG and writes it to this PC's clipboard; records it so it is not sent back.
  Future<bool> _writeLocalImage(Uint8List encoded) async {
    try {
      final codec = await ui.instantiateImageCodec(encoded);
      final frame = await codec.getNextFrame();
      final data = await frame.image.toByteData(format: ui.ImageByteFormat.rawStraightRgba);
      if (data == null) return false;
      _ownWriteHash = _hashBytes(encoded);
      await pc.pcClipSetImage(width: frame.image.width, height: frame.image.height, rgba: data.buffer.asUint8List());
      frame.image.dispose();
      _ownWriteToken = pc.pcClipChangeToken();
      _handledToken = _ownWriteToken;
      return true;
    } catch (_) {
      return false;
    }
  }

  bool get autoSync => settings.clipboardAutoSync;

  static String _hash(String s) => sha256.convert(utf8.encode(s)).toString();

  void attach() {
    _sub?.cancel();
    try {
      dev.setClipboardAutosync(enabled: autoSync);
      _sub = dev.watchClipboard().listen(_onPhonePush);
    } on BridgeError {
      // No client yet.
    }
  }

  void setAutoSync(bool v) {
    settings.clipboardAutoSync = v;
    try {
      dev.setClipboardAutosync(enabled: v);
    } on BridgeError {
      // Applied on attach.
    }
    _restartPoller();
    notifyListeners();
  }

  /// Tunnel became active / inactive. Content copied before the session is never auto-sent.
  void setConnected(bool connected) {
    isConnected = connected;
    if (connected) _handledToken = pc.pcClipChangeToken();
    _restartPoller();
  }

  void _restartPoller() {
    _poll?.cancel();
    _poll = null;
    if (autoSync && isConnected) {
      _poll = Timer.periodic(const Duration(milliseconds: 750), (_) => _tick());
    }
  }

  Future<void> _tick() async {
    final token = pc.pcClipChangeToken();
    if (token == _handledToken) return;
    _handledToken = token;
    if (token == _ownWriteToken) return;
    if (pc.pcClipIsConcealed()) return;
    String? text;
    try {
      text = await pc.pcClipGetText();
    } on BridgeError {
      return;
    }
    if (text == null || text.isEmpty) {
      await _tickImage();
      return;
    }
    if (utf8.encode(text).length > maxTextBytes) return;
    final h = _hash(text);
    if (h == _lastSentHash || h == _ownWriteHash) return;
    try {
      await dev.clipSetText(text: text);
      _lastSentHash = h;
    } on BridgeError {
      // Next change retries.
    }
  }

  Future<void> _tickImage() async {
    Uint8List? png;
    try {
      png = await _localImagePng();
    } catch (_) {
      return;
    }
    if (png == null || png.length > maxImageBytes) return;
    final h = _hashBytes(png);
    if (h == _lastSentHash || h == _ownWriteHash) return;
    try {
      await dev.clipSetImage(mime: 'image/png', bytes: png);
      _lastSentHash = h;
    } on BridgeError {
      // Next change retries.
    }
  }

  Future<void> _onPhonePush(dev.ClipPush p) async {
    if (!autoSync) return;
    final img = p.imageBytes;
    if (img != null) {
      if (img.length <= maxImageBytes) await _writeLocalImage(Uint8List.fromList(img));
      return;
    }
    final text = p.text;
    if (text == null || text.isEmpty || utf8.encode(text).length > maxTextBytes) return;
    await writeLocal(text);
  }

  /// Writes to this computer's clipboard and records it so it is not sent back.
  Future<void> writeLocal(String text, {bool concealed = false}) async {
    _ownWriteHash = _hash(text);
    try {
      await pc.pcClipSetText(text: text, concealed: concealed);
    } on BridgeError {
      return;
    }
    _ownWriteToken = pc.pcClipChangeToken();
    _handledToken = _ownWriteToken;
  }

  /// Copies a one-time code (concealed from clipboard monitors and history).
  Future<void> copyConcealed(String otp) => writeLocal(otp, concealed: true);

  Future<String?> push() async {
    String? text;
    try {
      text = await pc.pcClipGetText();
    } on BridgeError catch (e) {
      return _status(e.message);
    }
    if (text == null || text.isEmpty) {
      try {
        final png = await _localImagePng();
        if (png == null) return _status('Clipboard is empty');
        if (png.length > maxImageBytes) return _status('Too large for the phone');
        await dev.clipSetImage(mime: 'image/png', bytes: png);
        _lastSentHash = _hashBytes(png);
        return _status('Sent image to phone');
      } on BridgeError catch (e) {
        return _status(_message(e));
      }
    }
    if (utf8.encode(text).length > maxTextBytes) return _status('Too large for the phone');
    try {
      await dev.clipSetText(text: text);
      _lastSentHash = _hash(text);
      return _status('Sent to phone');
    } on BridgeError catch (e) {
      return _status(_message(e));
    }
  }

  Future<String?> pull() async {
    try {
      final text = await dev.clipGetText();
      if (text.isEmpty) return _status('Phone clipboard is empty');
      await writeLocal(text);
      return _status('Copied from phone');
    } on BridgeError catch (e) {
      if (e.kind == ErrorKind.remote && e.status == 404) {
        try {
          final img = await dev.clipGetImage();
          final ok = await _writeLocalImage(Uint8List.fromList(img.bytes));
          return _status(ok ? 'Copied image from phone' : 'Could not copy image');
        } on BridgeError catch (e2) {
          return _status(_message(e2));
        }
      }
      return _status(_message(e));
    }
  }

  String _status(String s) {
    statusLine = s;
    notifyListeners();
    return s;
  }

  static String _message(BridgeError e) => switch (e.kind) {
        ErrorKind.focusRequired => 'Open Conduit on the phone, then Pull again',
        ErrorKind.remote when e.status == 404 => 'Phone clipboard is empty',
        ErrorKind.remote when e.status == 413 => 'Too large for the phone',
        ErrorKind.remote when e.status == 503 => 'Clipboard unavailable',
        ErrorKind.notConnected => 'Phone not connected',
        _ => e.message,
      };

  @override
  void dispose() {
    _sub?.cancel();
    _poll?.cancel();
    super.dispose();
  }
}
