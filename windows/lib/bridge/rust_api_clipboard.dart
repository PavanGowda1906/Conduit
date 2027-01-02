part of 'rust_conduit_api.dart';

/// D6: the clipboard both ways. Contents pass through memory only. Everything written here is marked private, so
/// Windows keeps no copy of it and it is not sent back to the phone.
mixin _Clipboard on _Shared {
  static const _poll = Duration(milliseconds: 750);
  static const _maxTextBytes = 256 * 1024;
  static const _maxImageBytes = 8 * 1024 * 1024;

  /// A small file can unpack into a huge picture.
  static const _maxPixels = 50 * 1000 * 1000;

  final _clipOut = _Out<ClipboardStatus>();
  final _clipFeed = _Feed<device.ClipPush>();
  Timer? _clipTimer;
  bool _clipBusy = false;
  BigInt? _seenToken;

  /// Fingerprint of what went to the phone last: some phones send it back.
  String? _lastSent;
  late ClipboardStatus _clip = ClipboardStatus(enabled: _settings.clipboard.syncEnabled);

  @override
  Stream<ClipboardStatus> get clipboard => _clipOut.stream;
  @override
  Future<ClipboardStatus> clipboardStatus() async => _clip;

  bool get _syncs => _settings.clipboard.syncEnabled;

  @override
  void _attached() {
    super._attached();
    unawaited(_quietly(() => device.setClipboardAutosync(enabled: _syncs)));
    _clipFeed.listen(device.watchClipboard, (p) => unawaited(_onPhoneClip(p)));
  }

  @override
  void _cleared() {
    super._cleared();
    _clipFeed.stop();
    _lastSent = null;
    _setClip(ClipboardStatus(enabled: _syncs, pausedReason: _pause));
  }

  @override
  void _wentOnline() {
    super._wentOnline();
    _restartPolling();
  }

  @override
  void _wentOffline() {
    super._wentOffline();
    _restartPolling();
  }

  @override
  void _settingsChanged(AppSettings was) {
    super._settingsChanged(was);
    if (was.clipboard.syncEnabled == _syncs) return;
    unawaited(_quietly(() => device.setClipboardAutosync(enabled: _syncs)));
    _restartPolling();
  }

  @override
  void _closed() {
    super._closed();
    _clipFeed.stop();
    _clipTimer?.cancel();
    _clipOut.close();
  }

  String? get _pause => !_syncs ? 'disabled' : (_online ? null : 'phoneOffline');

  /// What was copied before now is never sent by itself.
  void _restartPolling() {
    _clipTimer?.cancel();
    _clipTimer = null;
    if (_syncs && _online) {
      _seenToken = pc.pcClipChangeToken();
      _clipTimer = Timer.periodic(_poll, (_) => unawaited(_look()));
    }
    _setClip(ClipboardStatus(enabled: _syncs, lastDirection: _clip.lastDirection, lastKind: _clip.lastKind, lastAt: _clip.lastAt, pausedReason: _pause));
  }

  void _setClip(ClipboardStatus s) {
    if (_disposed || s == _clip) return;
    _clip = s;
    _clipOut.add(s);
  }

  void _moved(ClipboardDirection d, ClipboardKind k) => _setClip(ClipboardStatus(enabled: _syncs, lastDirection: d, lastKind: k, lastAt: _now()));

  void _skipped(String reason) => _setClip(ClipboardStatus(enabled: _syncs, lastDirection: _clip.lastDirection, lastKind: _clip.lastKind, lastAt: _clip.lastAt, pausedReason: reason));

  Future<void> _look() async {
    final token = pc.pcClipChangeToken();
    if (_clipBusy || token == _seenToken) return;
    _seenToken = token;
    _clipBusy = true;
    try {
      await _send(token);
    } on rust.BridgeError {
      // The next copy tries again.
    } finally {
      _clipBusy = false;
    }
  }

  /// Sends what was copied on this PC. Null when it went out, or why not.
  Future<String?> _send(BigInt token) async {
    final read = await pc.pcClipReadForPhone();
    switch (read.kind) {
      case pc.ClipForPhone.concealed:
        _skipped('concealed');
        return 'concealed';
      case pc.ClipForPhone.tooLarge:
        _skipped('oversized');
        return 'oversized';
      case pc.ClipForPhone.text:
        final text = read.text ?? '';
        if (text.isEmpty) return 'empty';
        await device.clipSetText(text: text);
        _lastSent = _print(utf8.encode(text));
        _moved(ClipboardDirection.toPhone, ClipboardKind.text);
        return null;
      case pc.ClipForPhone.noText:
        final png = await _pcImage();
        // Something private may have been copied while the picture was read.
        if (png == null || pc.pcClipChangeToken() != token || pc.pcClipIsConcealed()) return 'empty';
        if (png.length > _maxImageBytes) {
          _skipped('oversized');
          return 'oversized';
        }
        await device.clipSetImage(mime: 'image/png', bytes: png);
        _lastSent = _print(png);
        _moved(ClipboardDirection.toPhone, ClipboardKind.image);
        return null;
    }
  }

  static String _print(List<int> bytes) => sha256.convert(bytes).toString();

  static Future<Uint8List?> _pcImage() async {
    final img = await pc.pcClipGetImage();
    if (img == null) return null;
    final buffer = await ui.ImmutableBuffer.fromUint8List(img.rgba);
    final raw = ui.ImageDescriptor.raw(buffer, width: img.width, height: img.height, pixelFormat: ui.PixelFormat.rgba8888);
    final codec = await raw.instantiateCodec();
    try {
      final image = (await codec.getNextFrame()).image;
      final png = await image.toByteData(format: ui.ImageByteFormat.png);
      image.dispose();
      return png?.buffer.asUint8List();
    } finally {
      codec.dispose();
      raw.dispose();
      buffer.dispose();
    }
  }

  Future<void> _onPhoneClip(device.ClipPush p) async {
    if (_disposed || !_syncs) return;
    await _quietly(() async {
      if (p.imageBytes case final bytes?) {
        if (bytes.length > _maxImageBytes) return _skipped('oversized');
        if (_print(bytes) != _lastSent && await _writeImage(bytes)) _moved(ClipboardDirection.fromPhone, ClipboardKind.image);
      } else if (p.text case final text? when text.isNotEmpty) {
        await _writeText(text);
      }
    });
  }

  /// Text from the phone onto this PC's clipboard. With [asked] the phone's user pressed Send: then it counts also when it
  /// came from this PC.
  Future<void> _writeText(String text, {bool asked = false}) async {
    final bytes = utf8.encode(text);
    if (bytes.length > _maxTextBytes) return _skipped('oversized');
    if (!asked && _print(bytes) == _lastSent) return;
    await pc.pcClipSetText(text: text, concealed: false);
    _seenToken = pc.pcClipChangeToken();
    _moved(ClipboardDirection.fromPhone, ClipboardKind.text);
  }

  Future<bool> _writeImage(Uint8List encoded) async {
    final ui.ImmutableBuffer buffer = await ui.ImmutableBuffer.fromUint8List(encoded);
    ui.ImageDescriptor? info;
    ui.Codec? codec;
    try {
      info = await ui.ImageDescriptor.encoded(buffer);
      if (info.width * info.height > _maxPixels) return false;
      codec = await info.instantiateCodec();
      final image = (await codec.getNextFrame()).image;
      final data = await image.toByteData(format: ui.ImageByteFormat.rawStraightRgba);
      final (w, h) = (image.width, image.height);
      image.dispose();
      if (data == null) return false;
      await pc.pcClipSetImage(width: w, height: h, rgba: data.buffer.asUint8List());
      _seenToken = pc.pcClipChangeToken();
      return true;
    } on rust.BridgeError {
      rethrow;
    } catch (_) {
      // Not a picture this PC can read.
      return false;
    } finally {
      codec?.dispose();
      info?.dispose();
      buffer.dispose();
    }
  }

  @override
  Future<void> setClipboardSync(bool enabled) => updateSettings(SettingsPatch(clipboard: ClipboardSettingsPatch(syncEnabled: enabled)));

  @override
  Future<void> copyClipboardToPhone() => _call(() async {
        _requireOnline();
        final token = pc.pcClipChangeToken();
        _seenToken = token;
        switch (await _send(token)) {
          case 'concealed':
            throw const ConduitFailure(FailureCode.permissionDenied, 'The copied item is marked as private.');
          case 'oversized':
            throw const ConduitFailure(FailureCode.invalidArgument, 'That is too large to send.');
          case 'empty':
            throw const ConduitFailure(FailureCode.notFound, 'There is no text or picture on the clipboard.');
        }
      });

  @override
  Future<void> sendTextToPhone(String text) => _call(() async {
        _requireOnline();
        final bytes = utf8.encode(text);
        if (bytes.isEmpty) throw const ConduitFailure.invalidArgument();
        if (bytes.length > _maxTextBytes) throw const ConduitFailure(FailureCode.invalidArgument, 'That text is too long to send.');
        await device.clipSetText(text: text);
        _lastSent = _print(bytes);
        _moved(ClipboardDirection.toPhone, ClipboardKind.text);
      });
}
