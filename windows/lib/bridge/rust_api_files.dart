part of 'rust_conduit_api.dart';

class _Transfer {
  _Transfer(this.info, this.remote, this.local);

  TransferInfo info;
  String remote;
  final String local;
}

/// D8: files and transfers. The core and the phone keep every path inside the shared storage; here paths are only
/// written the contract's way (`/sdcard/…`). One transfer runs at a time.
mixin _Files on _Shared, _Media {
  static const _page = 1000;
  static const _mostEntries = 50000;
  static const _mostTransfers = 200;
  static const _progress = Duration(milliseconds: 200);

  final _transfersOut = _Out<List<TransferInfo>>();
  final List<_Transfer> _transferList = [];
  _Transfer? _current;
  Timer? _progressTimer;
  int _transferCount = 0;

  @override
  Stream<List<TransferInfo>> get transfers => _transfersOut.stream;
  @override
  Future<List<TransferInfo>> transferHistory() async => List.unmodifiable([for (final t in _transferList) t.info]);

  @override
  void _cleared() {
    super._cleared();
    for (final t in [..._transferList]) {
      _stop(t);
    }
    _transferList.clear();
    _publishTransfers();
  }

  @override
  void _closed() {
    super._closed();
    _progressTimer?.cancel();
    if (_current case final t?) files.cancelTransfer(id: t.info.id);
    _transfersOut.close();
  }

  /// `/DCIM/a.jpg` -> `/sdcard/DCIM/a.jpg`.
  static String _shown(String corePath) => corePath == '/' ? '/sdcard' : '/sdcard$corePath';

  static String _nameOf(String path) => path.split(RegExp(r'[\\/]')).where((s) => s.isNotEmpty).lastOrNull ?? '';

  static VfsEntry _fileEntry(files.PhoneFile f) {
    final picture = f.mime.startsWith('image/') || f.mime.startsWith('video/');
    return VfsEntry(
      path: _shown(f.path),
      name: f.name,
      isDirectory: f.isDir,
      size: f.isDir ? null : f.size.toInt(),
      modified: f.mtimeMs > 0 ? DateTime.fromMillisecondsSinceEpoch(f.mtimeMs, isUtc: true) : null,
      mime: f.mime.isEmpty ? null : f.mime,
      isMedia: !f.isDir && (picture || f.mime.startsWith('audio/')),
      hasThumbnail: !f.isDir && picture,
    );
  }

  @override
  Future<List<VfsRoot>> vfsRoots() => _call(() async {
        _requireOnline();
        const shortcuts = [
          VfsRoot(id: 'dcim', label: 'Camera', path: '/sdcard/DCIM', kind: VfsRootKind.dcim),
          VfsRoot(id: 'downloads', label: 'Downloads', path: '/sdcard/Download', kind: VfsRootKind.downloads),
        ];
        // Not every phone has them.
        Future<bool> there(VfsRoot r) async {
          try {
            return (await files.stat(path: r.path)).isDir;
          } on rust.BridgeError catch (e) {
            if (e.kind == rust.ErrorKind.notFound) return false;
            rethrow;
          }
        }

        final found = await Future.wait(shortcuts.map(there));
        return [
          const VfsRoot(id: 'sdcard', label: 'Phone storage', path: '/sdcard', kind: VfsRootKind.sdcard),
          for (var i = 0; i < shortcuts.length; i++)
            if (found[i]) shortcuts[i],
        ];
      });

  @override
  Future<List<VfsEntry>> listDirectory(String path) => _call(() async {
        _requireOnline();
        final out = <VfsEntry>[];
        while (out.length < _mostEntries) {
          final page = await files.listDir(path: path, offset: out.length, limit: _page);
          out.addAll(page.entries.map(_fileEntry));
          if (!page.hasMore || page.entries.isEmpty) break;
        }
        return out;
      });

  @override
  Future<List<VfsEntry>> searchFiles(String query, {String? underPath, int? limit}) => _call(() async {
        _requireOnline();
        final q = query.trim();
        if (q.isEmpty) return const [];
        final root = underPath ?? '/sdcard';
        try {
          final page = await files.searchFiles(root: root, query: q, limit: (limit ?? 200).clamp(1, 500));
          return [for (final f in page.entries) _fileEntry(f)];
        } on rust.BridgeError catch (e) {
          // An older phone app does not know the search and says "not found" about the top folder.
          if (e.kind == rust.ErrorKind.notFound && root == '/sdcard') throw const ConduitFailure(FailureCode.unsupported, 'The Conduit app on the phone cannot search.');
          rethrow;
        }
      });

  @override
  Future<VfsStat> statFile(String path) => _call(() async {
        _requireOnline();
        final e = _fileEntry(await files.stat(path: path));
        return VfsStat(path: e.path, isDirectory: e.isDirectory, size: e.size, modified: e.modified, mime: e.mime);
      });

  @override
  Future<Uint8List?> thumbnail(String path, {int maxEdge = 256}) => _call(() async {
        _requireOnline();
        try {
          return await files.thumbnail(path: path, maxPx: maxEdge.clamp(16, 256));
        } on rust.BridgeError catch (e) {
          // The phone has no preview for it.
          if (e.kind == rust.ErrorKind.notFound || e.kind == rust.ErrorKind.fileSystem) return null;
          rethrow;
        }
      });

  @override
  Future<void> createDirectory(String path) => _call(() async {
        _requireOnline();
        await files.mkdir(path: path);
      });

  @override
  Future<void> renamePath(String from, String to) => _call(() async {
        _requireOnline();
        await files.rename(from: from, to: to, overwrite: false);
      });

  @override
  Future<void> deletePath(String path, {bool recursive = false}) => _call(() async {
        _requireOnline();
        await files.delete(path: path, recursive: recursive);
        unawaited(_readStorage());
      });

  // Transfers -------------------------------------------------------------------------------------------

  @override
  Future<String> enqueueDownload(String remotePath, String localPath) async {
    _requireOnline();
    final name = _nameOf(localPath);
    // Rust checks it again; this way the user hears it at once.
    if (!File(localPath).isAbsolute || name.isEmpty || windowsSafeFileName(name) != name) throw const ConduitFailure.invalidArgument();
    return _enqueue(TransferDirection.download, remotePath, localPath);
  }

  /// [remotePath] is a folder, which is made when it is missing, or the full path of the new file.
  @override
  Future<String> enqueueUpload(String localPath, String remotePath) async {
    _requireOnline();
    final file = File(localPath);
    if (!file.isAbsolute || !remotePath.startsWith('/')) throw const ConduitFailure.invalidArgument();
    final int size;
    try {
      if (!await FileSystemEntity.isFile(localPath)) throw const ConduitFailure.notFound();
      size = await file.length();
    } on FileSystemException {
      throw const ConduitFailure.notFound();
    }
    return _enqueue(TransferDirection.upload, remotePath, localPath, size: size);
  }

  String _enqueue(TransferDirection d, String remote, String local, {int? size}) {
    final id = 'transfer-${_now().microsecondsSinceEpoch}-${++_transferCount}';
    _transferList.insert(
      0,
      _Transfer(TransferInfo(id: id, direction: d, remotePath: remote, localName: _nameOf(local), bytesTotal: size, state: TransferState.queued, startedAt: _now(), sequence: _nextSequence()), remote, local),
    );
    final old = [..._transferList.where((t) => !t.info.isActive).skip(_mostTransfers)];
    _transferList.removeWhere(old.contains);
    _publishTransfers();
    unawaited(_runNext());
    return id;
  }

  void _publishTransfers() {
    if (!_disposed) _transfersOut.add(List.unmodifiable([for (final t in _transferList) t.info]));
  }

  void _update(_Transfer t, {String? remotePath, int? total, int? done, TransferState? state, FailureCode? error}) {
    final i = t.info;
    t.info = TransferInfo(
      id: i.id,
      direction: i.direction,
      remotePath: remotePath ?? i.remotePath,
      localName: i.localName,
      bytesTotal: total ?? i.bytesTotal,
      bytesDone: done ?? i.bytesDone,
      state: state ?? i.state,
      error: error,
      startedAt: i.startedAt,
      finishedAt: state == null || state == TransferState.running ? null : _now(),
      sequence: _nextSequence(),
    );
    _publishTransfers();
  }

  Future<void> _runNext() async {
    if (_current != null || _disposed) return;
    // The list is newest first.
    final t = _transferList.where((t) => t.info.state == TransferState.queued).lastOrNull;
    if (t == null) return;
    _current = t;
    _update(t, state: TransferState.running);
    _progressTimer = Timer.periodic(_progress, (_) => _readProgress(t));
    try {
      final int size;
      if (t.info.direction == TransferDirection.download) {
        size = (await files.runDownload(id: t.info.id, remotePath: t.remote, localPath: t.local)).toInt();
      } else {
        t.remote = await _uploadTarget(t);
        if (t.info.state == TransferState.running) _update(t, remotePath: t.remote);
        // Cancelled while the folder was made: nothing was sent, and nothing may be.
        if (t.info.state != TransferState.running) throw const ConduitFailure.cancelled();
        size = (await files.runUpload(id: t.info.id, localPath: t.local, remotePath: t.remote)).size.toInt();
      }
      _finish(t, size: size);
    } on rust.BridgeError catch (e) {
      _finish(t, failure: _failure(e).code);
    } on ConduitFailure catch (e) {
      _finish(t, failure: e.code);
    } finally {
      _progressTimer?.cancel();
      _progressTimer = null;
      _current = null;
    }
    if (_disposed) return;
    if (t.info.direction == TransferDirection.upload && t.info.state == TransferState.done) unawaited(_readStorage());
    unawaited(_runNext());
  }

  void _finish(_Transfer t, {int? size, FailureCode? failure}) {
    if (!t.info.isActive) {
      // It was cancelled, but had arrived already: say what is true.
      if (size != null && _transferList.contains(t)) _update(t, total: size, done: size, state: TransferState.done);
      return;
    }
    _update(t, total: size, done: size, error: failure, state: switch (failure) { null => TransferState.done, FailureCode.cancelled => TransferState.cancelled, _ => TransferState.failed });
  }

  void _readProgress(_Transfer t) {
    if (_disposed || t.info.state != TransferState.running) return;
    final down = t.info.direction == TransferDirection.download;
    final p = files.runningTransfers().where((p) => p.toPc == down && p.name == _nameOf(t.remote)).lastOrNull;
    if (p == null || p.doneBytes.toInt() == t.info.bytesDone) return;
    _update(t, total: p.totalBytes.toInt(), done: p.doneBytes.toInt());
  }

  /// The full path on the phone for an upload.
  Future<String> _uploadTarget(_Transfer t) async {
    final name = _nameOf(t.local);
    final asked = t.remote.replaceAll(RegExp(r'/+$'), '');
    try {
      final there = await files.stat(path: asked.isEmpty ? '/' : asked);
      return there.isDir ? '$asked/$name' : asked;
    } on rust.BridgeError catch (e) {
      if (e.kind != rust.ErrorKind.notFound) rethrow;
    }
    if (_nameOf(asked) == name) return asked;
    var folder = '';
    for (final part in asked.split('/').where((s) => s.isNotEmpty)) {
      folder = '$folder/$part';
      if (folder == '/sdcard') continue;
      try {
        await files.mkdir(path: folder);
      } on rust.BridgeError catch (e) {
        // It is there already.
        if (e.kind != rust.ErrorKind.conflict) rethrow;
      }
    }
    return '$asked/$name';
  }

  void _stop(_Transfer t) {
    if (!t.info.isActive) return;
    if (identical(t, _current)) files.cancelTransfer(id: t.info.id);
    _update(t, state: TransferState.cancelled, error: FailureCode.cancelled);
  }

  @override
  Future<void> cancelTransfer(String transferId) async {
    final t = _transferList.where((t) => t.info.id == transferId).firstOrNull;
    if (t == null) throw const ConduitFailure.notFound();
    _stop(t);
  }

  @override
  Future<void> clearTransferHistory() async {
    _transferList.removeWhere((t) => !t.info.isActive);
    _publishTransfers();
  }

  // Windows' own dialogs ---------------------------------------------------------------------------------

  static List<XTypeGroup> _types(FileDialogRequest r) => [if (r.extensions case final e? when e.isNotEmpty) XTypeGroup(label: e.map((x) => '.$x').join(', '), extensions: e)];

  static Future<T> _dialog<T>(Future<T> Function() open) async {
    try {
      return await open();
    } catch (_) {
      // The error may name folders of the user.
      throw const ConduitFailure(FailureCode.hostUnavailable, 'The file dialog did not open.');
    }
  }

  @override
  Future<String?> pickFile(FileDialogRequest request) => _dialog(() async => (await openFile(acceptedTypeGroups: _types(request), initialDirectory: request.initialDirectory))?.path);

  @override
  Future<List<String>> pickFiles(FileDialogRequest request) => _dialog(() async => [for (final f in await openFiles(acceptedTypeGroups: _types(request), initialDirectory: request.initialDirectory)) f.path]);

  @override
  Future<String?> pickFolder(FileDialogRequest request) => _dialog(() => getDirectoryPath(initialDirectory: request.initialDirectory));

  @override
  Future<String?> pickSaveFile(FileDialogRequest request) =>
      _dialog(() async => (await getSaveLocation(acceptedTypeGroups: _types(request), initialDirectory: request.initialDirectory, suggestedName: request.suggestedName))?.path);
}
