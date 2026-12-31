// Files: the phone's storage roots, breadcrumbs, a lazy folder listing (ListView.builder), search under the
// current folder, kind filters with a picture grid, thumbnails cached in memory only, download / upload through
// the host's file dialogs, new folder, rename, delete (with confirmation) and the transfers panel.
// The core owns the /sdcard jail and refuses the protected roots; the UI disables those actions first.
// Names and paths are user data: rendered only, never printed or logged.

import 'dart:async';
import 'dart:typed_data';

import 'package:flutter/widgets.dart' hide ClipboardStatus;
import 'package:material_ui/material_ui.dart' show showMenu, PopupMenuItem, PopupMenuEntry;

import '../../app/windows_safety.dart';
import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../../core/failure_copy.dart';
import '../../core/session_copy.dart';
import '../../design/look.dart';
import '../../shell/page.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../../ui/pixel/buttons.dart';
import '../../ui/pixel/controls.dart';
import '../../ui/pixel/surfaces.dart';
import '../../ui/pixel/tactile.dart';
import 'files_common.dart';
import 'transfers_panel.dart';

enum FilesFilter {
  all('All', 'folder'),
  photos('Pictures', 'photo'),
  videos('Videos', 'movie'),
  audio('Audio', 'audiotrack'),
  documents('Documents', 'description');

  const FilesFilter(this.label, this.icon);

  final String label;
  final String icon;

  bool accepts(VfsEntry e) => switch (this) {
    all => true,
    photos => kindOf(e) == FileKind.image,
    videos => kindOf(e) == FileKind.video,
    audio => kindOf(e) == FileKind.audio,
    documents => kindOf(e) == FileKind.document,
  };
}

enum FilesSort {
  name('Name'),
  size('Size'),
  modified('Date'),
  kind('Type');

  const FilesSort(this.label);

  final String label;
}

/// One transfer started from this page, kept in memory so a failed one can be sent again.
typedef _Retry = ({TransferDirection direction, String remote, String local});

class FilesPage extends StatefulWidget {
  const FilesPage({super.key});

  @override
  State<FilesPage> createState() => _FilesPageState();
}

class _FilesPageState extends State<FilesPage> {
  late final ConduitEnv _env;
  bool _wasOnline = false;

  List<VfsRoot>? _roots;
  ConduitFailure? _rootsError;
  String? _path;
  List<VfsEntry>? _entries;
  ConduitFailure? _error;
  int _token = 0;

  final _search = TextEditingController();
  Timer? _debounce;
  List<VfsEntry>? _hits;
  bool _searching = false;
  int _searchToken = 0;

  FilesFilter _filter = FilesFilter.all;
  FilesSort _sort = FilesSort.name;
  bool _ascending = true;

  /// Thumbnails by phone path, this page's lifetime only (never written anywhere).
  final Map<String, Uint8List?> _thumbs = {};
  final Set<String> _thumbsLoading = {};

  bool _showTransfers = false;
  final Map<String, _Retry> _retry = {};
  final Set<String> _seenUploads = {};

  @override
  void initState() {
    super.initState();
    _env = context.envRead;
    _env.session.addListener(_onSession);
    _env.transfers.addListener(_onTransfers);
    _seenUploads.addAll([...?_env.transfers.value].where((t) => t.state == TransferState.done).map((t) => t.id));
    _showTransfers = [...?_env.transfers.value].any((t) => t.isActive);
    _onSession();
  }

  @override
  void dispose() {
    _env.session.removeListener(_onSession);
    _env.transfers.removeListener(_onTransfers);
    _debounce?.cancel();
    _search.dispose();
    super.dispose();
  }

  void _onSession() {
    final online = _env.online;
    if (online && !_wasOnline) unawaited(_loadRoots());
    _wasOnline = online;
  }

  /// Reloads the folder when an upload into it finishes.
  void _onTransfers() {
    for (final t in [...?_env.transfers.value]) {
      if (t.direction != TransferDirection.upload || t.state != TransferState.done || !_seenUploads.add(t.id)) continue;
      final dest = t.remotePath;
      if (dest != null && _path != null && (normalizePhonePath(dest) == _path || parentOf(dest) == _path)) unawaited(_reload());
    }
  }

  Future<void> _loadRoots() async {
    try {
      final roots = await _env.api.vfsRoots();
      if (!mounted) return;
      setState(() {
        _roots = roots;
        _rootsError = null;
      });
      if (roots.isNotEmpty) await _open(_path ?? roots.first.path);
    } on ConduitFailure catch (f) {
      if (mounted) setState(() => _rootsError = f);
    }
  }

  Future<void> _open(String path) async {
    final token = ++_token;
    _debounce?.cancel();
    setState(() {
      _path = normalizePhonePath(path);
      _entries = null;
      _error = null;
      _hits = null;
      _searching = false;
      _search.clear();
    });
    await _list(token);
  }

  /// Lists the current folder again without clearing what is shown.
  Future<void> _reload() => _list(++_token);

  Future<void> _list(int token) async {
    final path = _path;
    if (path == null) return;
    try {
      final list = await _env.api.listDirectory(path);
      if (!mounted || token != _token) return;
      setState(() {
        _entries = list;
        _error = null;
      });
    } on ConduitFailure catch (f) {
      if (!mounted || token != _token) return;
      setState(() => _error = f);
    }
  }

  void _onSearch(String q) {
    _debounce?.cancel();
    if (q.trim().isEmpty) {
      _searchToken++;
      setState(() {
        _hits = null;
        _searching = false;
      });
      return;
    }
    _debounce = Timer(const Duration(milliseconds: 300), () => _runSearch(q.trim()));
  }

  Future<void> _runSearch(String q) async {
    final token = ++_searchToken;
    setState(() => _searching = true);
    try {
      final hits = await _env.api.searchFiles(q, underPath: _path, limit: 200);
      if (!mounted || token != _searchToken) return;
      setState(() {
        _hits = hits;
        _searching = false;
      });
    } on ConduitFailure catch (f) {
      if (!mounted || token != _searchToken) return;
      setState(() => _searching = false);
      _env.messages.failure(f);
    }
  }

  void _clearSearch() {
    _search.clear();
    _onSearch('');
  }

  Uint8List? _thumb(VfsEntry e) {
    if (e.hasThumbnail != true) return null;
    if (_thumbs.containsKey(e.path)) return _thumbs[e.path];
    if (_thumbsLoading.add(e.path)) {
      _env.api.thumbnail(e.path, maxEdge: 256).then((b) => b, onError: (Object _) => null).then((b) {
        if (mounted) setState(() => _thumbs[e.path] = b);
      });
    }
    return null;
  }

  List<VfsEntry> get _visible {
    final source = _hits ?? _entries ?? const <VfsEntry>[];
    final list = source.where(_filter.accepts).toList();
    int by(VfsEntry a, VfsEntry b) => switch (_sort) {
      FilesSort.name => a.name.toLowerCase().compareTo(b.name.toLowerCase()),
      FilesSort.size => (a.size ?? -1).compareTo(b.size ?? -1),
      FilesSort.modified => (a.modified ?? DateTime(0)).compareTo(b.modified ?? DateTime(0)),
      FilesSort.kind => kindLabel(a).compareTo(kindLabel(b)),
    };
    list.sort((a, b) {
      if (a.isDirectory != b.isDirectory) return a.isDirectory ? -1 : 1;
      final c = by(a, b);
      return _ascending ? c : -c;
    });
    return list;
  }

  // ---- actions ------------------------------------------------------------------------------------------

  void _open2(VfsEntry e) => e.isDirectory ? _open(e.path) : _details(e);

  Future<void> _download(VfsEntry e) async {
    final api = _env.api;
    final suggested = windowsSafeFileName(e.name, fallback: 'Phone file');
    final ext = extensionOf(suggested);
    String? id;
    final ok = await _env.messages.run(() async {
      final picked = await api.pickSaveFile(FileDialogRequest(title: 'Save to this PC', suggestedName: suggested, extensions: ext.isEmpty ? null : [ext]));
      if (picked == null) return;
      final local = safeLocalPath(picked);
      id = await api.enqueueDownload(e.path, local);
      _retry[id!] = (direction: TransferDirection.download, remote: e.path, local: local);
    });
    if (ok && id != null && mounted) {
      setState(() => _showTransfers = true);
      _env.messages.success('Download started');
    }
  }

  Future<void> _upload() async {
    final dest = _path;
    if (dest == null) return;
    final api = _env.api;
    var count = 0;
    final ok = await _env.messages.run(() async {
      final paths = await api.pickFiles(const FileDialogRequest(title: 'Send files to the phone', multiSelect: true));
      for (final local in paths) {
        final id = await api.enqueueUpload(local, dest);
        _retry[id] = (direction: TransferDirection.upload, remote: dest, local: local);
        count++;
      }
    });
    if (ok && count > 0 && mounted) {
      setState(() => _showTransfers = true);
      _env.messages.success(count == 1 ? 'Upload started' : '$count uploads started');
    }
  }

  Future<void> _retryTransfer(String id) async {
    final r = _retry[id];
    if (r == null) return;
    await _env.messages.run(() async {
      final next = r.direction == TransferDirection.download ? await _env.api.enqueueDownload(r.remote, r.local) : await _env.api.enqueueUpload(r.local, r.remote);
      _retry[next] = r;
    }, done: 'Trying again');
  }

  Future<void> _newFolder() async {
    final dir = _path;
    if (dir == null) return;
    final name = await askName(context, title: 'New folder', action: 'Create');
    if (name == null) return;
    if (await _env.messages.run(() => _env.api.createDirectory(joinPath(dir, name)), done: 'Folder created')) await _reload();
  }

  void _refuseProtected(String what) => _env.messages.show(AppMessage('This folder cannot be $what', tone: MessageTone.warning, hint: 'Conduit never changes the top of the phone storage.'));

  Future<void> _rename(VfsEntry e) async {
    if (isProtectedPath(e.path)) return _refuseProtected('renamed');
    final name = await askName(context, title: e.isDirectory ? 'Rename folder' : 'Rename file', action: 'Rename', initial: e.name);
    if (name == null || name == e.name) return;
    if (await _env.messages.run(() => _env.api.renamePath(e.path, joinPath(parentOf(e.path), name)), done: 'Renamed')) await _reload();
  }

  Future<void> _delete(VfsEntry e) async {
    if (isProtectedPath(e.path)) return _refuseProtected('deleted');
    if (_env.currentSettings.files.confirmDelete) {
      final ok = await confirmAction(
        context,
        title: 'Delete “${e.name}”?',
        message: e.isDirectory ? 'The folder and everything in it are deleted from the phone. This cannot be undone.' : 'The file is deleted from the phone. This cannot be undone.',
        action: 'Delete',
      );
      if (!ok) return;
    }
    if (await _env.messages.run(() => _env.api.deletePath(e.path, recursive: e.isDirectory), done: 'Deleted')) {
      _hits?.removeWhere((h) => h.path == e.path);
      await _reload();
    }
  }

  Future<void> _details(VfsEntry e) async {
    VfsStat? s;
    if (!await _env.messages.run(() async => s = await _env.api.statFile(e.path)) || !mounted) return;
    final stat = s!;
    await showPixelDialog<void>(
      context,
      title: e.name,
      body: (ctx) {
        final p = ctx.palette;
        Widget row(String k, String v) => Padding(
          padding: const EdgeInsets.symmetric(vertical: 4),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              SizedBox(
                width: 92,
                child: Text(k, style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
              ),
              Expanded(
                child: Text(v, style: PixelType.bodyMedium.copyWith(color: p.onSurface)),
              ),
            ],
          ),
        );
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            row('Type', stat.isDirectory ? 'Folder' : (stat.mime ?? kindLabel(e))),
            if (!stat.isDirectory) row('Size', formatBytes(stat.size)),
            if (stat.modified != null) row('Modified', dateTime(stat.modified!)),
            row('On the phone', stat.path),
          ],
        );
      },
      actions: (ctx) => [
        if (!stat.isDirectory)
          PixelPillButton(
            'Download',
            icon: 'download',
            onPressed: () {
              Navigator.of(ctx).pop();
              _download(e);
            },
          ),
        PixelPillButton('Close', role: PillRole.primary, onPressed: () => Navigator.of(ctx).pop()),
      ],
    );
  }

  Future<void> _menu(BuildContext anchor, VfsEntry e, {Offset? at}) async {
    final protected = isProtectedPath(e.path);
    final items = <(String, VoidCallback, bool)>[
      if (e.isDirectory) ('Open', () => _open(e.path), true) else ('Download…', () => _download(e), true),
      ('Details', () => _details(e), true),
      ('Rename…', () => _rename(e), !protected),
      ('Delete…', () => _delete(e), !protected),
    ];
    final overlay = Overlay.of(anchor).context.findRenderObject() as RenderBox?;
    final box = anchor.findRenderObject() as RenderBox?;
    if (overlay == null || box == null) return;
    final origin = at != null ? overlay.globalToLocal(at) : box.localToGlobal(Offset(0, box.size.height + 4), ancestor: overlay);
    final p = context.palette;
    final picked = await showMenu<int>(
      context: anchor,
      position: RelativeRect.fromRect(origin & Size.zero, Offset.zero & overlay.size),
      color: p.surfaceContainerHigh,
      shape: squircle(16),
      constraints: const BoxConstraints(minWidth: 168),
      items: <PopupMenuEntry<int>>[
        for (final (i, (label, _, enabled)) in items.indexed)
          PopupMenuItem<int>(
            value: i,
            enabled: enabled,
            height: 36,
            child: Text(
              label,
              style: PixelType.labelLarge.copyWith(color: (label.startsWith('Delete') ? p.error : p.onSurface).withValues(alpha: enabled ? 1 : 0.45)),
            ),
          ),
      ],
    );
    if (picked != null) items[picked].$2();
  }

  // ---- build --------------------------------------------------------------------------------------------

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    return ListenableBuilder(
      listenable: Listenable.merge([env.session, env.transfers]),
      builder: (context, _) {
        final active = [...?env.transfers.value].where((t) => t.isActive).length;
        final ready = env.online && _path != null;
        return ConduitPage(
          title: 'Files',
          subtitle: env.online ? 'Your phone’s storage. Downloads go to this PC; uploads go to the folder you are in.' : null,
          scroll: false,
          actions: [
            if (env.online)
              PixelPillButton(
                active > 0 ? 'Transfers · $active' : 'Transfers',
                icon: 'swap_vert',
                role: _showTransfers ? PillRole.primary : PillRole.tonal,
                onPressed: () => setState(() => _showTransfers = !_showTransfers),
              ),
            PixelPillButton('New folder', icon: 'create_new_folder', enabled: ready, onPressed: _newFolder),
            PixelPillButton('Upload', icon: 'upload_file', role: PillRole.primary, enabled: ready, onPressed: _upload),
          ],
          children: [
            Expanded(
              child: env.online ? _body(context) : const SingleChildScrollView(child: OfflineState(what: 'your phone’s files')),
            ),
          ],
        );
      },
    );
  }

  Widget _body(BuildContext context) {
    if (_rootsError != null) {
      return Align(
        alignment: Alignment.topCenter,
        child: FailureState(failure: _rootsError!, onRetry: _loadRoots),
      );
    }
    final roots = _roots;
    if (roots == null) return const LoadingState(label: 'Reading phone storage…');
    return LayoutBuilder(
      builder: (context, c) {
        final wide = c.maxWidth >= 860;
        final panel = _showTransfers ? TransfersPanel(onClose: () => setState(() => _showTransfers = false), canRetry: _retry.containsKey, onRetry: _retryTransfer) : null;
        final main = Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (!wide) ...[_rootChips(roots), const SizedBox(height: 12)],
            _toolbar(roots, stacked: (wide ? c.maxWidth - 216 - (panel == null ? 0 : 320) : c.maxWidth) < 640),
            const SizedBox(height: 12),
            _filters(),
            const SizedBox(height: 12),
            Expanded(child: !wide && panel != null ? panel : _content()),
          ],
        );
        if (!wide) return main;
        return Row(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            SizedBox(width: 196, child: _sidebar(roots)),
            const SizedBox(width: 20),
            Expanded(child: main),
            if (panel != null) ...[const SizedBox(width: 20), SizedBox(width: 300, child: panel)],
          ],
        );
      },
    );
  }

  VfsRoot? _rootOf(List<VfsRoot> roots, String path) {
    VfsRoot? best;
    for (final r in roots) {
      final rp = normalizePhonePath(r.path);
      if ((path == rp || path.startsWith('$rp/')) && (best == null || rp.length > best.path.length)) best = r;
    }
    return best;
  }

  static String _rootIcon(VfsRootKind k) => switch (k) {
    VfsRootKind.internal || VfsRootKind.sdcard => 'smartphone',
    VfsRootKind.media => 'photo',
    VfsRootKind.downloads => 'download',
    VfsRootKind.dcim => 'photo_camera',
  };

  Widget _sidebar(List<VfsRoot> roots) {
    final p = context.palette;
    final current = _path == null ? null : _rootOf(roots, _path!);
    final cloud = context.env.capabilities.cloudFilesAvailable;
    return SingleChildScrollView(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(14, 2, 0, 8),
            child: Text('On the phone', style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
          ),
          for (final r in roots)
            Padding(
              padding: const EdgeInsets.only(bottom: 4),
              child: PixelTactile(
                onTap: () => _open(r.path),
                semanticLabel: r.label,
                focusShape: FocusShape.rounded,
                focusRadius: 20,
                builder: (context, hovered, _) {
                  final on = r.id == current?.id;
                  return Container(
                    height: 44,
                    padding: const EdgeInsets.symmetric(horizontal: 14),
                    decoration: on
                        ? surfaceDecoration(context, base: p.secondaryContainer, radius: 20)
                        : ShapeDecoration(color: hovered ? p.surfaceContainerHigh : const Color(0x00000000), shape: lookShape(20)),
                    child: Row(
                      children: [
                        PixelIcon(_rootIcon(r.kind), size: 20, filled: on, color: on ? p.onSecondaryContainer : p.onSurfaceVariant),
                        const SizedBox(width: 12),
                        Expanded(
                          child: Text(
                            r.label,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: PixelType.labelLarge.copyWith(color: on ? p.onSecondaryContainer : p.onSurface),
                          ),
                        ),
                      ],
                    ),
                  );
                },
              ),
            ),
          if (cloud) ...[const SizedBox(height: 12), const _CloudFilesNote()],
        ],
      ),
    );
  }

  Widget _rootChips(List<VfsRoot> roots) {
    final current = _path == null ? null : _rootOf(roots, _path!);
    return Wrap(
      spacing: 8,
      runSpacing: 8,
      children: [for (final r in roots) PixelFilterChip(r.label, icon: _rootIcon(r.kind), selected: r.id == current?.id, showCheckmark: false, onTap: () => _open(r.path))],
    );
  }

  /// [stacked]: the search field gets its own line (a narrow column, e.g. beside the transfers panel).
  Widget _toolbar(List<VfsRoot> roots, {bool stacked = false}) {
    final search = PillTextField(controller: _search, hint: 'Search this folder', icon: 'search', height: 36, onChanged: _onSearch, onClear: _clearSearch);
    final bar = _bar(roots, search, stacked);
    return stacked ? Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [bar, const SizedBox(height: 10), search]) : bar;
  }

  Widget _bar(List<VfsRoot> roots, Widget search, bool stacked) {
    final p = context.palette;
    final path = _path ?? '/sdcard';
    // Crumbs always start at the top of phone storage; the sidebar has the shortcuts.
    final top = roots.where((r) => normalizePhonePath(r.path) == '/sdcard').firstOrNull;
    const rootPath = '/sdcard';
    final crumbs = <(String, String)>[(top?.label ?? 'Phone storage', rootPath)];
    var acc = rootPath;
    for (final seg in (path.startsWith(rootPath) ? path.substring(rootPath.length) : '').split('/').where((s) => s.isNotEmpty)) {
      acc = '$acc/$seg';
      crumbs.add((seg, acc));
    }
    final atRoot = crumbs.length == 1;
    return Row(
      children: [
        Opacity(
          opacity: atRoot ? 0.4 : 1,
          child: PixelIconCircle('arrow_upward', size: 34, iconSize: 18, tooltip: 'Up one folder', onPressed: atRoot ? null : () => _open(parentOf(path))),
        ),
        const SizedBox(width: 8),
        Expanded(
          child: SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: Row(
              children: [
                for (final (i, (label, at)) in crumbs.indexed) ...[
                  if (i > 0)
                    Padding(
                      padding: const EdgeInsets.symmetric(horizontal: 2),
                      child: PixelIcon('chevron_right', size: 16, color: p.outline),
                    ),
                  PixelTactile(
                    onTap: i == crumbs.length - 1 ? null : () => _open(at),
                    semanticLabel: i == crumbs.length - 1 ? '$label, current folder' : label,
                    builder: (context, hovered, _) {
                      final last = i == crumbs.length - 1;
                      return Container(
                        height: 30,
                        padding: const EdgeInsets.symmetric(horizontal: 12),
                        alignment: Alignment.center,
                        decoration: ShapeDecoration(color: last ? p.secondaryContainer : (hovered ? p.surfaceContainerHigh : p.surfaceContainer), shape: const StadiumBorder()),
                        child: Text(label, style: PixelType.labelMedium.copyWith(color: last ? p.onSecondaryContainer : p.onSurface)),
                      );
                    },
                  ),
                ],
              ],
            ),
          ),
        ),
        if (!stacked) ...[const SizedBox(width: 12), SizedBox(width: 230, child: search)],
        const SizedBox(width: 8),
        Builder(
          builder: (anchor) => PixelPillButton('${_sort.label} ${_ascending ? '↑' : '↓'}', icon: 'swap_vert', height: 36, onPressed: () => _sortMenu(anchor)),
        ),
        const SizedBox(width: 8),
        PixelIconCircle('refresh', size: 36, iconSize: 18, tooltip: 'Refresh', onPressed: _reload),
      ],
    );
  }

  Future<void> _sortMenu(BuildContext anchor) async {
    final overlay = Overlay.of(anchor).context.findRenderObject() as RenderBox?;
    final box = anchor.findRenderObject() as RenderBox?;
    if (overlay == null || box == null) return;
    final p = context.palette;
    final at = box.localToGlobal(Offset(0, box.size.height + 4), ancestor: overlay);
    final picked = await showMenu<FilesSort>(
      context: anchor,
      position: RelativeRect.fromRect(at & Size.zero, Offset.zero & overlay.size),
      color: p.surfaceContainerHigh,
      shape: squircle(16),
      items: [
        for (final s in FilesSort.values)
          PopupMenuItem(
            value: s,
            height: 36,
            child: Text(s == _sort ? '${s.label} (${_ascending ? 'A to Z' : 'Z to A'})' : s.label, style: PixelType.labelLarge.copyWith(color: p.onSurface)),
          ),
      ],
    );
    if (picked == null || !mounted) return;
    setState(() {
      if (picked == _sort) {
        _ascending = !_ascending;
      } else {
        _sort = picked;
        _ascending = picked == FilesSort.name || picked == FilesSort.kind;
      }
    });
  }

  Widget _filters() => Wrap(
    spacing: 8,
    runSpacing: 8,
    children: [for (final f in FilesFilter.values) PixelFilterChip(f.label, icon: f.icon, selected: _filter == f, onTap: () => setState(() => _filter = f))],
  );

  Widget _content() {
    final error = _error;
    if (error != null) {
      if (error.code == FailureCode.permissionDenied) return _PermissionCard(onRetry: _reload);
      return Align(
        alignment: Alignment.topCenter,
        child: FailureState(failure: error, onRetry: _reload),
      );
    }
    if (_entries == null) return const LoadingState(label: 'Reading the folder…');
    if (_searching && _hits == null) return const LoadingState(label: 'Searching…');
    final items = _visible;
    if (items.isEmpty) {
      final (icon, title, msg) = _hits != null
          ? ('search', 'No matches', 'Nothing in this folder or below it matches that search.')
          : _filter != FilesFilter.all
          ? (_filter.icon, 'No ${_filter.label.toLowerCase()} here', 'This folder has no ${_filter.label.toLowerCase()}. Choose All to see everything in it.')
          : ('folder_open', 'This folder is empty', 'Upload files from this PC or make a new folder.');
      return SingleChildScrollView(
        child: PixelEmptyState(icon: icon, title: title, message: msg),
      );
    }
    if (_filter == FilesFilter.photos || _filter == FilesFilter.videos) return _grid(items);
    return ListView.builder(
      padding: const EdgeInsets.only(bottom: 8),
      itemCount: items.length,
      itemBuilder: (context, i) => Padding(
        key: ValueKey(items[i].path),
        padding: EdgeInsets.only(top: i > 0 ? 2 : 0),
        child: PixelGroupRow(position: SegmentPosition.of(i, items.length), useHighestOnHover: true, padding: const EdgeInsets.fromLTRB(12, 10, 10, 10), child: _row(items[i])),
      ),
    );
  }

  Widget _row(VfsEntry e) {
    final p = context.palette;
    final meta = <String>[
      e.isDirectory ? (e.childCount == null ? 'Folder' : (e.childCount == 1 ? '1 item' : '${e.childCount} items')) : formatBytes(e.size),
      if (e.modified != null) shortDate(e.modified!),
      if (_hits != null) parentOf(e.path),
    ].join(' · ');
    return Builder(
      builder: (anchor) => GestureDetector(
        onSecondaryTapUp: (d) => _menu(anchor, e, at: d.globalPosition),
        child: Row(
          children: [
            Expanded(
              child: PixelTactile(
                onTap: () => _open2(e),
                semanticLabel: '${e.name}, ${e.isDirectory ? 'folder' : kindLabel(e).toLowerCase()}',
                focusShape: FocusShape.rounded,
                focusRadius: 12,
                pressedScale: 0.99,
                builder: (context, _, _) => Row(
                  children: [
                    _Tile(entry: e, thumb: _thumb(e), size: 40),
                    const SizedBox(width: 14),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            e.name,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: PixelType.labelLarge.copyWith(color: p.onSurface),
                          ),
                          const SizedBox(height: 2),
                          Text(
                            meta,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant),
                          ),
                        ],
                      ),
                    ),
                  ],
                ),
              ),
            ),
            const SizedBox(width: 12),
            if (!e.isDirectory) ...[PixelPillButton('Download', icon: 'download', role: PillRole.surface, height: 30, onPressed: () => _download(e)), const SizedBox(width: 6)],
            PixelIconCircle('more_vert', size: 30, iconSize: 17, color: p.surfaceContainerLow, iconColor: p.onSurfaceVariant, tooltip: 'More for ${e.name}', onPressed: () => _menu(anchor, e)),
          ],
        ),
      ),
    );
  }

  Widget _grid(List<VfsEntry> items) => LayoutBuilder(
    builder: (context, c) {
      const gap = 12.0, min = 150.0;
      final n = ((c.maxWidth + gap) / (min + gap)).floor().clamp(1, 12);
      final w = (c.maxWidth - gap * (n - 1)) / n;
      final rows = (items.length + n - 1) ~/ n;
      return ListView.builder(
        itemCount: rows,
        itemBuilder: (context, r) => Padding(
          padding: EdgeInsets.only(top: r > 0 ? gap : 0),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              for (var j = r * n; j < (r + 1) * n && j < items.length; j++) ...[if (j > r * n) const SizedBox(width: gap), SizedBox(width: w, child: _card(items[j], w))],
            ],
          ),
        ),
      );
    },
  );

  Widget _card(VfsEntry e, double w) {
    final p = context.palette;
    return Builder(
      builder: (anchor) => GestureDetector(
        onSecondaryTapUp: (d) => _menu(anchor, e, at: d.globalPosition),
        child: PixelTactile(
          onTap: () => _open2(e),
          semanticLabel: '${e.name}, ${kindLabel(e).toLowerCase()}',
          focusShape: FocusShape.rounded,
          focusRadius: 20,
          pressedScale: 0.98,
          builder: (context, hovered, _) => Container(
            padding: const EdgeInsets.all(8),
            decoration: surfaceDecoration(context, base: hovered ? p.surfaceContainerHighest : p.surfaceContainerHigh, radius: 20),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                _Tile(entry: e, thumb: _thumb(e), size: w - 16, height: 110),
                const SizedBox(height: 8),
                Text(
                  e.name,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: PixelType.labelMedium.copyWith(color: p.onSurface),
                ),
                Text(formatBytes(e.size), style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// Keeps a PC path the user picked, with its last segment made Windows-safe (SECURITY-WINDOWS §1.1).
String safeLocalPath(String picked) {
  final i = picked.lastIndexOf(RegExp(r'[\\/]'));
  return i < 0 ? windowsSafeFileName(picked) : picked.substring(0, i + 1) + windowsSafeFileName(picked.substring(i + 1));
}

/// The icon tile, with the thumbnail drawn over it when the phone has one.
class _Tile extends StatelessWidget {
  const _Tile({required this.entry, required this.thumb, required this.size, this.height});

  final VfsEntry entry;
  final Uint8List? thumb;
  final double size;
  final double? height;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final dir = entry.isDirectory;
    final h = height ?? size;
    final radius = height == null ? 12.0 : 14.0;
    return ClipRSuperellipse(
      borderRadius: BorderRadius.circular(radius),
      child: SizedBox(
        width: size,
        height: h,
        child: Stack(
          fit: StackFit.expand,
          children: [
            ColoredBox(
              color: dir ? p.primaryContainer.withValues(alpha: 0.22) : p.surfaceContainerLow,
              child: Center(
                child: PixelIcon(iconFor(entry), size: height == null ? 20 : 30, filled: dir, color: dir ? p.primary : p.onSurfaceVariant),
              ),
            ),
            if (thumb != null) Image.memory(thumb!, fit: BoxFit.cover, gaplessPlayback: true, errorBuilder: (_, _, _) => const SizedBox.shrink()),
          ],
        ),
      ),
    );
  }
}

/// All Files Access is off on the phone: say so and how to fix it.
class _PermissionCard extends StatelessWidget {
  const _PermissionCard({required this.onRetry});

  final VoidCallback onRetry;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Align(
      alignment: Alignment.topCenter,
      child: PixelCard(
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            PixelIcon('shield', size: 24, filled: true, color: p.error),
            const SizedBox(width: 14),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text('Conduit cannot read the phone’s storage', style: PixelType.titleMedium.copyWith(color: p.onSurface)),
                  const SizedBox(height: 4),
                  Text(
                    'Turn on All Files Access for Conduit on the phone: Settings > Apps > Conduit > Files and media > Allow management of all files. '
                    'On Android 15 and 16, if the switch is greyed out, open Conduit’s app info, tap ⋮ and allow restricted settings first.',
                    style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant),
                  ),
                ],
              ),
            ),
            const SizedBox(width: 12),
            PixelPillButton('Retry', icon: 'refresh', onPressed: onRetry),
          ],
        ),
      ),
    );
  }
}

/// Shown only when this PC can mount the phone in Explorer (W-P3-03). Never claims a mount that is not there.
class _CloudFilesNote extends StatelessWidget {
  const _CloudFilesNote();

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return FutureBuilder<CloudFilesStatus>(
      future: context.envRead.api.cloudFilesStatus(),
      builder: (context, snap) {
        final s = snap.data;
        if (s == null || !s.available) return const SizedBox.shrink();
        return Container(
          padding: const EdgeInsets.all(14),
          decoration: surfaceDecoration(context, base: p.surfaceContainer, radius: 18),
          child: Text(
            s.mounted ? 'The phone is also in File Explorer. You can browse it here too.' : 'The phone is not in File Explorer right now. You can browse it here.',
            style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant),
          ),
        );
      },
    );
  }
}
