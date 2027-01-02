part of 'rust_conduit_api.dart';

class _Incoming {
  _Incoming.text(this.share, this.text) : file = null, index = 0;
  _Incoming.file(this.share, this.index, this.file) : text = null;

  final BigInt share;
  final int index;
  final String? text;
  final incoming.SharedFile? file;
  bool saving = false;
}

/// D10: what the phone sends here. Nothing is opened or saved before the user accepts. Files and text are saved to
/// Downloads\Conduit; the phone's "Send clipboard" goes onto this PC's clipboard, as its user asked there.
mixin _Sharing on _Shared, _Clipboard {
  static const _maxFiles = 32;
  static const _maxPending = 100;
  static const _maxFileBytes = 4 * 1024 * 1024 * 1024;

  final _handoffOut = _Out<HandoffRequest>();
  final _sharesOut = _Out<IncomingShare>();
  final _shareFeed = _Feed<incoming.IncomingShare>();
  final Map<String, Uri> _links = {};
  final Map<String, _Incoming> _pendingShares = {};
  int _incomingCount = 0;

  @override
  Stream<HandoffRequest> get incomingHandoff => _handoffOut.stream;
  @override
  Stream<IncomingShare> get incomingShares => _sharesOut.stream;

  @override
  void _attached() {
    super._attached();
    _shareFeed.listen(incoming.watchShares, (s) => unawaited(_onShare(s)));
  }

  @override
  void _cleared() {
    super._cleared();
    _shareFeed.stop();
    _links.clear();
    _pendingShares.clear();
  }

  @override
  void _closed() {
    super._closed();
    _shareFeed.stop();
    _links.clear();
    _pendingShares.clear();
    _handoffOut.close();
    _sharesOut.close();
  }

  String _newId(String kind) => '$kind-${++_incomingCount}';

  Future<void> _onShare(incoming.IncomingShare s) async {
    if (_disposed || _links.length + _pendingShares.length >= _maxPending) return;
    switch (s.kind) {
      case incoming.ShareKind.offline:
        return;
      case incoming.ShareKind.clipboard:
        if (s.text.isNotEmpty) await _quietly(() => _writeText(s.text, asked: true));
      case incoming.ShareKind.url:
        final uri = Uri.tryParse(s.text.trim());
        if (uri == null || !_isWebUri(uri)) return _offerText(s);
        final id = _newId('link');
        _links[id] = uri;
        _handoffOut.add(HandoffRequest(id: id, phoneId: _phoneId ?? '', kind: HandoffKind.url, url: uri.toString(), receivedAt: _now()));
      case incoming.ShareKind.text:
        _offerText(s);
      case incoming.ShareKind.files:
        final tooLarge = s.files.any((f) => f.sizeBytes > BigInt.from(_maxFileBytes));
        if (s.files.isEmpty || s.files.length > _maxFiles || tooLarge) return _quietly(() => incoming.releaseShared(shareId: s.shareId));
        for (final (i, f) in s.files.indexed) {
          final id = _newId('file');
          _pendingShares[id] = _Incoming.file(s.shareId, i, f);
          final name = windowsSafeFileName(f.name, fallback: 'Shared file ${i + 1}');
          _sharesOut.add(IncomingShare(id: id, kind: f.mime.startsWith('image/') ? ShareKind.image : ShareKind.file, preview: name, mime: f.mime, size: f.sizeBytes.toInt(), receivedAt: _now()));
        }
    }
  }

  void _offerText(incoming.IncomingShare s) {
    if (s.text.isEmpty || s.text.length > _Clipboard._maxTextBytes) return;
    final id = _newId('text');
    _pendingShares[id] = _Incoming.text(s.shareId, s.text);
    _sharesOut.add(IncomingShare(id: id, kind: ShareKind.text, preview: s.text, mime: 'text/plain', receivedAt: _now()));
  }

  @override
  Future<void> respondToHandoff(String id, HandoffDecision decision) => _call(() async {
        final uri = _links[id];
        if (uri == null) throw const ConduitFailure.notFound();
        if (decision == HandoffDecision.accept) await openExternalUri(uri);
        _links.remove(id);
      });

  /// A failed save can be tried again: the card stays.
  @override
  Future<void> respondToShare(String id, ShareDecision decision) => _call(() async {
        final s = _pendingShares[id];
        if (s == null) throw const ConduitFailure.notFound();
        if (s.saving) throw const ConduitFailure(FailureCode.conflict, 'It is being saved already.');
        if (decision == ShareDecision.accept) {
          s.saving = true;
          try {
            await _save(s);
          } finally {
            s.saving = false;
          }
        }
        _pendingShares.remove(id);
        // The phone may delete its copies once all files of the share were answered.
        if (s.file != null && !_pendingShares.values.any((p) => p.file != null && p.share == s.share)) {
          unawaited(_quietly(() => incoming.releaseShared(shareId: s.share)));
        }
      });

  Future<void> _save(_Incoming s) async {
    if (s.text case final text?) return incoming.saveSharedText(name: 'Text from phone.txt', text: text);
    _requireOnline();
    final f = s.file!;
    await incoming.saveShared(shareId: s.share, index: s.index, name: windowsSafeFileName(f.name, fallback: 'Shared file ${s.index + 1}'), expectedSize: f.sizeBytes);
  }

  @override
  Future<void> sendUriToPhone(Uri uri) => _call(() async {
        _requireOnline();
        if (!_isWebUri(uri)) throw const ConduitFailure(FailureCode.invalidArgument, 'Only http and https links can be sent to the phone.');
        await handoff.handoffOpenUrl(url: uri.toString());
      });

  @override
  Future<void> openExternalUri(Uri uri) => _call(() async {
        if (!_isWebUri(uri)) throw const ConduitFailure.invalidArgument();
        await handoff.openWebLink(url: uri.toString());
      });
}
