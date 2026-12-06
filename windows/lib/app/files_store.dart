// Port of FileBrowserStore.swift. Paths are virtual (`/` = the phone's shared storage); file
// contents never touch disk except as the user's own downloads.


import 'dart:async';

import 'package:flutter/foundation.dart';

import '../src/rust/api/files.dart' as rf;
import '../src/rust/api/types.dart';

enum SortKey { name, size, modified }

enum FilesTab {
  browse('Browse', 'folder_open', null),
  recent('Recent', 'schedule', rf.MediaKind.recent),
  images('Images', 'photo', rf.MediaKind.images),
  videos('Videos', 'movie', rf.MediaKind.videos),
  audio('Audio', 'graphic_eq', rf.MediaKind.audio),
  documents('Documents', 'description', rf.MediaKind.documents),
  whatsapp('WhatsApp', 'chat', rf.MediaKind.whatsApp),
  downloads('Downloads', 'download', rf.MediaKind.downloads);

  const FilesTab(this.title, this.icon, this.media);
  final String title;
  final String icon;
  final rf.MediaKind? media;
}

/// Protected roots: never renamed or deleted (also enforced in Rust and on the phone).
bool isProtectedRoot(String path) {
  final p = path.replaceAll(RegExp(r'^/+|/+$'), '');
  return p.isEmpty || p == 'sdcard' || p == 'storage' || p == 'storage/emulated/0';
}

String parentPath(String path) {
  final p = path.replaceAll(RegExp(r'/+$'), '');
  final i = p.lastIndexOf('/');
  return i <= 0 ? '/' : p.substring(0, i);
}

String childPath(String dir, String name) => dir == '/' ? '/$name' : '$dir/$name';

class FilesStore extends ChangeNotifier {
  String path = '/';
  List<rf.PhoneFile> entries = const [];
  rf.Storage? storage;
  bool isLoading = false;
  bool isTransferring = false;
  String? error;
  String? notice;
  SortKey sortKey = SortKey.name;
  bool ascending = true;
  String filter = '';
  FilesTab tab = FilesTab.browse;
  List<rf.PhoneFile> media = const [];
  int mediaTotal = 0;
  bool isLoadingMedia = false;
  bool privacyBlur = false;
  int _loadGen = 0;
  int _mediaGen = 0;
  bool _connected = false;
  Timer? _mediaDebounce;

  final _thumbs = <String, Uint8List>{};
  final _thumbInFlight = <String>{};

  /// Paths whose thumbnail failed (documents, audio...): not re-requested on every rebuild.
  final _thumbFailed = <String>{};

  List<rf.PhoneFile> get visibleEntries {
    final q = filter.trim().toLowerCase();
    final list = entries.where((e) => q.isEmpty || e.name.toLowerCase().contains(q)).toList();
    int cmp(rf.PhoneFile a, rf.PhoneFile b) {
      if (a.isDir != b.isDir) return a.isDir ? -1 : 1;
      final r = switch (sortKey) {
        SortKey.name => a.name.toLowerCase().compareTo(b.name.toLowerCase()),
        SortKey.size => a.size.compareTo(b.size),
        SortKey.modified => a.mtimeMs.compareTo(b.mtimeMs),
      };
      return ascending ? r : -r;
    }

    list.sort(cmp);
    return list;
  }

  void onConnection(bool active) {
    _connected = active;
    if (active) {
      _thumbFailed.clear();
      loadStorage();
      if (entries.isEmpty || error != null) load(path);
      if (tab.media != null) loadMedia();
    } else {
      storage = null;
      notifyListeners();
    }
  }

  /// Mac `toggleSort`: the same key flips the order, a new key sorts ascending.
  void toggleSort(SortKey key) {
    if (sortKey == key) {
      ascending = !ascending;
    } else {
      sortKey = key;
      ascending = true;
    }
    notifyListeners();
  }

  /// Search text (shared by Browse and Media); on a media tab the query is re-run, debounced.
  void setFilter(String value) {
    if (value == filter) return;
    filter = value;
    notifyListeners();
    if (tab.media != null) {
      _mediaDebounce?.cancel();
      _mediaDebounce = Timer(const Duration(milliseconds: 250), loadMedia);
    }
  }

  void clearNotice() {
    if (notice == null) return;
    notice = null;
    notifyListeners();
  }

  /// Mac `navigate(to:)`: no reload when already there with entries.
  void navigate(String dir) {
    final d = dir.isEmpty ? '/' : dir;
    if (d == path && entries.isNotEmpty) return;
    load(d);
  }

  /// Mac `refresh()`: the directory and the storage summary.
  void refresh() {
    load(path);
    loadStorage();
  }

  Future<void> loadStorage() async {
    try {
      storage = await rf.storageSummary();
    } on BridgeError {
      storage = null;
    }
    notifyListeners();
  }

  Future<void> load(String dir) async {
    final gen = ++_loadGen;
    path = dir;
    isLoading = true;
    error = null;
    notifyListeners();
    final all = <rf.PhoneFile>[];
    try {
      var offset = 0;
      while (true) {
        final page = await rf.listDir(path: dir, offset: offset, limit: 500);
        if (gen != _loadGen) return;
        all.addAll(page.entries);
        if (!page.hasMore || page.entries.isEmpty) break;
        offset += page.entries.length;
      }
      entries = all;
    } on BridgeError catch (e) {
      if (gen != _loadGen) return;
      entries = const [];
      error = message(e);
    } finally {
      if (gen == _loadGen) {
        isLoading = false;
        notifyListeners();
      }
    }
  }

  void open(rf.PhoneFile f) {
    if (f.isDir) load(f.path);
  }

  void up() => navigate(parentPath(path));

  /// Breadcrumbs: ("Phone", "/"), then each path component.
  List<(String, String)> get crumbs {
    final out = <(String, String)>[('Phone', '/')];
    var acc = '';
    for (final part in path.split('/').where((s) => s.isNotEmpty)) {
      acc = '$acc/$part';
      out.add((part, acc));
    }
    return out;
  }

  Future<String?> mkdir(String name) async {
    final n = name.trim();
    if (n.isEmpty || n.contains('/')) return 'Invalid folder name';
    return _op(() => rf.mkdir(path: childPath(path, n)));
  }

  Future<String?> rename(rf.PhoneFile f, String newName) async {
    final n = newName.trim();
    if (isProtectedRoot(f.path)) return 'Cannot rename this folder';
    if (n.isEmpty || n.contains('/')) return 'Invalid file name';
    return _op(() => rf.rename(from: f.path, to: childPath(parentPath(f.path), n), overwrite: false));
  }

  Future<String?> delete(rf.PhoneFile f) async {
    if (isProtectedRoot(f.path)) return 'Cannot delete this folder';
    final err = await _op(() => rf.delete(path: f.path, recursive: f.isDir));
    if (err == null) await loadStorage();
    return err;
  }

  Future<String?> _op(Future<void> Function() op) async {
    try {
      await op();
      await load(path);
      return null;
    } on BridgeError catch (e) {
      return message(e);
    }
  }

  Future<String?> download(rf.PhoneFile f, String localPath) async {
    isTransferring = true;
    notifyListeners();
    try {
      await rf.download(remotePath: f.path, localPath: localPath);
      notice = 'Downloaded ${f.name}';
      return null;
    } on BridgeError catch (e) {
      return message(e);
    } finally {
      isTransferring = false;
      notifyListeners();
    }
  }

  /// Uploads one at a time, stopping at the first error.
  Future<String?> upload(List<String> localPaths) async {
    isTransferring = true;
    notifyListeners();
    try {
      for (final local in localPaths) {
        final name = local.split(RegExp(r'[\\/]')).last;
        await rf.upload(localPath: local, remotePath: childPath(path, name), overwrite: false);
      }
      notice = localPaths.length == 1 ? 'Uploaded ${localPaths.first.split(RegExp(r'[\\/]')).last}' : 'Uploaded ${localPaths.length} files';
      await load(path);
      await loadStorage();
      return null;
    } on BridgeError catch (e) {
      return message(e);
    } finally {
      isTransferring = false;
      notifyListeners();
    }
  }

  List<rf.Transfer> history() {
    try {
      return rf.transferHistory();
    } on BridgeError {
      return const [];
    }
  }

  Future<void> selectTab(FilesTab t) async {
    tab = t;
    notifyListeners();
    if (t.media != null) await loadMedia();
  }

  Future<void> loadMedia() async {
    _mediaDebounce?.cancel();
    final kind = tab.media;
    if (kind == null) return;
    _thumbFailed.clear(); // one retry per load, never per rebuild
    final gen = ++_mediaGen;
    if (!_connected) {
      media = const [];
      mediaTotal = 0;
      isLoadingMedia = false;
      notifyListeners();
      return;
    }
    isLoadingMedia = true;
    error = null;
    notifyListeners();
    try {
      final r = await rf.mediaQuery(kind: kind, search: filter.isEmpty ? null : filter, offset: 0, limit: 200);
      if (gen != _mediaGen) return;
      media = r.entries;
      mediaTotal = r.totalCount;
    } on BridgeError catch (e) {
      if (gen != _mediaGen) return;
      media = const [];
      mediaTotal = 0;
      error = message(e);
    } finally {
      if (gen == _mediaGen) {
        isLoadingMedia = false;
        notifyListeners();
      }
    }
  }

  Uint8List? thumbnail(String path) {
    final t = _thumbs.remove(path);
    if (t != null) {
      _thumbs[path] = t;
      return t;
    }
    if (!_connected || _thumbFailed.contains(path)) return null;
    if (_thumbInFlight.add(path)) {
      rf.thumbnail(path: path, maxPx: 128).then((bytes) {
        if (bytes.isEmpty) {
          _thumbFailed.add(path);
          return;
        }
        _thumbs[path] = bytes;
        while (_thumbs.length > 128) {
          _thumbs.remove(_thumbs.keys.first);
        }
        notifyListeners();
      }).catchError((Object _) {
        // Best-effort, like the Mac: remember the failure instead of retrying on every rebuild.
        _thumbFailed.add(path);
      }).whenComplete(() => _thumbInFlight.remove(path));
    }
    return null;
  }

  void togglePrivacyBlur() {
    privacyBlur = !privacyBlur;
    notifyListeners();
  }

  /// Same copy as FileBrowserStore.message(for:).
  static String message(BridgeError e) => switch (e.kind) {
        ErrorKind.notConnected || ErrorKind.noClient => 'Phone not connected',
        ErrorKind.timeout => 'Phone did not answer',
        ErrorKind.permissionDenied => 'Storage permission not granted on the phone',
        ErrorKind.notFound => 'File or folder not found',
        ErrorKind.conflict => 'A file or folder with that name already exists',
        ErrorKind.fileSystem => 'File error: ${e.message}',
        ErrorKind.remote when e.status == 403 => 'Storage permission not granted on the phone',
        ErrorKind.remote when e.status == 404 => 'File or folder not found',
        ErrorKind.remote => 'Phone error ${e.status}',
        _ => 'File operation failed',
      };

  @override
  void dispose() {
    _mediaDebounce?.cancel();
    super.dispose();
  }
}

String formatBytes(num bytes) {
  const units = ['bytes', 'KB', 'MB', 'GB', 'TB'];
  var v = bytes.toDouble();
  var i = 0;
  while (v >= 1000 && i < units.length - 1) {
    v /= 1000;
    i++;
  }
  if (i == 0) return '${bytes.toInt()} bytes';
  return '${v >= 100 ? v.toStringAsFixed(0) : v.toStringAsFixed(1)} ${units[i]}';
}
