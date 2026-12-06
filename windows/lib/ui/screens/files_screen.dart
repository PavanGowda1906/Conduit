// Port of UI/FilesView.swift (docs/mac-design-spec.md section 6 "Files"): filter chips (Browse + 7
// media categories), Privacy Blur, Transfer History, breadcrumbs, grouped file rows, the adaptive
// media grid and the bottom-right FABs. File names and paths are rendered only, never logged.

import 'package:file_selector/file_selector.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:material_ui/material_ui.dart' show TextField, InputDecoration, InputBorder, Tooltip, Material, MaterialType;

import '../../app/env.dart';
import '../../app/files_store.dart';
import '../../src/rust/api/files.dart' as rf;
import '../../theme/motion.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../pixel/buttons.dart';
import '../pixel/controls.dart';
import '../pixel/surfaces.dart';
import '../pixel/tactile.dart';
import '../shell/nav_pill.dart';
import 'files/files_common.dart';
import 'files/files_sheets.dart';

class FilesScreen extends StatefulWidget {
  const FilesScreen({super.key});

  @override
  State<FilesScreen> createState() => _FilesScreenState();
}

class _FilesScreenState extends State<FilesScreen> {
  late final TextEditingController _search;
  String? _banner;
  bool _picking = false;

  FilesStore get _files => AppEnv.read(context).files;

  @override
  void initState() {
    super.initState();
    _search = TextEditingController();
    // Mac onAppear: reload when connected. Deferred: the store notifies synchronously.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      final env = AppEnv.read(context);
      _search.text = env.files.filter;
      if (!env.tunnel.isActive) return;
      if (env.files.tab == FilesTab.browse) {
        env.files.load(env.files.path);
      } else {
        env.files.loadMedia();
      }
      env.files.loadStorage();
    });
  }

  @override
  void dispose() {
    _search.dispose();
    super.dispose();
  }

  void _show(String? error) {
    if (mounted && error != null) setState(() => _banner = error);
  }

  // MARK: - Actions

  Future<void> _download(rf.PhoneFile item) async {
    final env = AppEnv.read(context);
    if (!env.tunnel.isActive) return _show('Phone not connected');
    if (_picking) return;
    _picking = true;
    try {
      final location = await getSaveLocation(suggestedName: item.name);
      if (location == null) return;
      _show(await env.files.download(item, location.path));
    } finally {
      _picking = false;
    }
  }

  Future<void> _upload() async {
    final env = AppEnv.read(context);
    if (!env.tunnel.isActive) return _show('Phone not connected');
    if (_picking) return;
    _picking = true;
    try {
      final picked = await openFiles();
      if (picked.isEmpty) return;
      _show(await env.files.upload([for (final f in picked) f.path]));
    } finally {
      _picking = false;
    }
  }

  Future<void> _newFolder() async {
    final files = _files;
    final name = await showNameSheet(context, title: 'New Folder', hint: 'Folder name', confirm: 'Create', confirmIcon: 'create_new_folder');
    if (name == null) return;
    _show(await files.mkdir(name));
  }

  Future<void> _rename(rf.PhoneFile item) async {
    final files = _files;
    final name = await showNameSheet(context, title: 'Rename', hint: 'New name', confirm: 'Rename', initial: item.name);
    if (name == null) return;
    _show(await files.rename(item, name));
  }

  Future<void> _delete(rf.PhoneFile item) async {
    final files = _files;
    if (!await confirmDelete(context, item)) return;
    _show(await files.delete(item));
  }

  void _openItem(rf.PhoneFile item) {
    if (item.isDir) {
      _files.navigate(item.path);
    } else {
      _download(item);
    }
  }

  List<FilesMenuItem?> _fileMenu(rf.PhoneFile item) {
    final protected = isProtectedRoot(item.path);
    return [
      item.isDir ? FilesMenuItem('Open', () => _files.navigate(item.path)) : FilesMenuItem('Download…', () => _download(item)),
      null,
      FilesMenuItem('Rename…', () => _rename(item), enabled: !protected),
      FilesMenuItem('Delete…', () => _delete(item), enabled: !protected, destructive: true),
    ];
  }

  List<FilesMenuItem?> _mediaMenu(rf.PhoneFile item) => [
    FilesMenuItem('Download…', () => _download(item)),
    FilesMenuItem('Reveal in Browse', () {
      _files.selectTab(FilesTab.browse);
      _files.navigate(parentPath(item.path));
    }),
  ];

  // MARK: - Build

  @override
  Widget build(BuildContext context) {
    final env = AppEnv.of(context);
    final files = env.files;
    final active = env.tunnel.isActive;
    final isBrowse = files.tab == FilesTab.browse;
    final storage = files.storage;
    final showFabs = isBrowse && active;
    final spring = PixelMotion.defaultSpatial;

    return Stack(
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(28, 20, 28, 0),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              _header(files, active),
              const SizedBox(height: 16),
              _filterChips(files, active),
              if (storage != null && !storage.allFilesAccess && active) ...[const SizedBox(height: 16), _allFilesBanner(files)],
              if (_banner != null) ...[
                const SizedBox(height: 16),
                PixelBanner(message: _banner!, tone: BannerTone.error, action: 'Dismiss', onAction: () => setState(() => _banner = null)),
              ],
              if (!isBrowse && active && files.error != null) ...[
                const SizedBox(height: 16),
                PixelBanner(message: files.error!, tone: BannerTone.error, action: 'Retry', onAction: files.loadMedia),
              ],
              if (files.notice != null) ...[
                const SizedBox(height: 16),
                // The notice names the file; Privacy Blur swaps it for a generic line.
                PixelBanner(message: files.privacyBlur ? 'Transfer complete' : files.notice!, action: 'Dismiss', onAction: files.clearNotice),
              ],
              const SizedBox(height: 16),
              isBrowse ? _browseUtilityBar(files, active) : _mediaUtilityBar(files, active),
              const SizedBox(height: 16),
              Expanded(child: isBrowse ? _browseContent(files, active) : _mediaContent(files, active)),
            ],
          ),
        ),
        Positioned(
          right: 28,
          bottom: floatingNavClearance + 4,
          child: AnimatedSwitcher(
            duration: spring.duration,
            transitionBuilder: (child, a) {
              // drive()/chain() add no listeners, so rebuilding this builder leaks nothing.
              final fade = FadeTransition(opacity: a.drive(CurveTween(curve: Curves.easeOut)), child: child);
              if (PixelMotion.reduceMotion) return fade;
              return ScaleTransition(
                alignment: Alignment.bottomRight,
                scale: a.drive(Tween(begin: 0.8, end: 1.0).chain(CurveTween(curve: spring.curve))),
                child: fade,
              );
            },
            child: showFabs
                ? Row(
                    key: const ValueKey('fabs'),
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      PixelFab(icon: 'create_new_folder', title: 'New Folder', tonal: true, onPressed: _newFolder),
                      const SizedBox(width: 12),
                      PixelFab(icon: 'upload_file', title: 'Upload', onPressed: _upload),
                    ],
                  )
                : const SizedBox.shrink(key: ValueKey('none')),
          ),
        ),
      ],
    );
  }

  // MARK: - Header & filter chips

  Widget _header(FilesStore files, bool active) {
    final p = context.palette;
    final s = files.storage;
    return Row(
      children: [
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            mainAxisSize: MainAxisSize.min,
            children: [
              Text('Files', style: PixelType.headlineMedium.copyWith(color: p.onSurface)),
              const SizedBox(height: 4),
              if (s != null)
                Text(
                  '${formatBytes(s.freeBytes.toInt())} free of ${formatBytes(s.totalBytes.toInt())}',
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: PixelType.numeric(13, weight: 500).copyWith(color: p.onSurfaceVariant),
                )
              else
                Text(
                  active ? 'Loading storage…' : 'Connect your phone to browse storage',
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant),
                ),
            ],
          ),
        ),
        const SizedBox(width: 12),
        if (files.isTransferring) ...[
          Container(
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
            decoration: ShapeDecoration(color: p.surfaceContainerHigh, shape: const StadiumBorder()),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                FilesSpinner(small: true, color: p.primary),
                const SizedBox(width: 6),
                Text('Transferring…', style: PixelType.labelSmall.copyWith(color: p.primary)),
              ],
            ),
          ),
          const SizedBox(width: 12),
        ],
        Tooltip(
          message: 'Blur thumbnails, filenames, and paths',
          waitDuration: const Duration(milliseconds: 600),
          child: PixelFilterChip(
            'Privacy Blur',
            icon: files.privacyBlur ? 'visibility_off' : 'visibility',
            selected: files.privacyBlur,
            showCheckmark: false,
            onTap: files.togglePrivacyBlur,
          ),
        ),
        const SizedBox(width: 12),
        PixelPillButton('Transfer History', icon: 'history', role: PillRole.tonal, height: 36, onPressed: () => showTransferHistory(context)),
        const SizedBox(width: 12),
        // Mount in Explorer arrives in a later step; shown disabled like the Mac's unavailable state.
        const PixelPillButton('Mount', icon: 'folder_shared', role: PillRole.tonal, height: 36, enabled: false),
      ],
    );
  }

  Widget _filterChips(FilesStore files, bool active) {
    return SingleChildScrollView(
      scrollDirection: Axis.horizontal,
      padding: const EdgeInsets.symmetric(vertical: 2),
      child: Row(
        children: [
          for (final t in FilesTab.values) ...[
            if (t != FilesTab.browse) const SizedBox(width: 8),
            PixelFilterChip(
              t.title,
              icon: t.icon,
              selected: files.tab == t,
              onTap: () {
                files.selectTab(t);
                if (t == FilesTab.browse && active) files.load(files.path);
              },
            ),
          ],
        ],
      ),
    );
  }

  Widget _allFilesBanner(FilesStore files) {
    final p = context.palette;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 10),
      decoration: ShapeDecoration(color: p.errorContainer, shape: squircle(18)),
      child: Row(
        children: [
          PixelIcon('shield', size: 18, filled: true, color: p.onErrorContainer),
          const SizedBox(width: 10),
          Expanded(
            child: Text(
              'All Files Access is disabled on the phone. Enable it in Conduit on Android to browse files.',
              style: PixelType.bodyMedium.copyWith(color: p.onErrorContainer),
            ),
          ),
          const SizedBox(width: 10),
          PixelPillButton('Refresh', icon: 'refresh', role: PillRole.surface, height: 32, onPressed: files.refresh),
        ],
      ),
    );
  }

  // MARK: - Browse mode

  Widget _browseUtilityBar(FilesStore files, bool active) {
    return Row(
      children: [
        Expanded(
          child: Align(alignment: Alignment.centerLeft, child: _breadcrumbs(files)),
        ),
        const SizedBox(width: 12),
        _searchPill(files),
        const SizedBox(width: 10),
        _sortMenu(files),
        const SizedBox(width: 10),
        _refreshButton(active, files.refresh),
      ],
    );
  }

  Widget _breadcrumbs(FilesStore files) {
    final p = context.palette;
    final crumbs = files.crumbs;
    final atRoot = files.path == '/';
    return ConstrainedBox(
      constraints: const BoxConstraints(maxWidth: 460),
      child: SingleChildScrollView(
        scrollDirection: Axis.horizontal,
        child: Row(
          children: [
            Tooltip(
              message: 'Up',
              waitDuration: const Duration(milliseconds: 600),
              child: Opacity(
                opacity: atRoot ? 0.4 : 1,
                child: PixelIconCircle(
                  'chevron_left',
                  size: 32,
                  iconSize: 18,
                  weight: IconWeight.regular,
                  color: p.surfaceContainerHigh,
                  hoverColor: p.surfaceContainerHigh,
                  tooltip: 'Up',
                  onPressed: atRoot ? null : files.up,
                ),
              ),
            ),
            for (var i = 0; i < crumbs.length; i++) ...[
              const SizedBox(width: 4),
              if (i > 0) ...[PixelIcon('chevron_right', size: 14, color: p.outline), const SizedBox(width: 4)],
              _crumb(files, crumbs[i], index: i, isLast: i == crumbs.length - 1),
            ],
          ],
        ),
      ),
    );
  }

  Widget _crumb(FilesStore files, (String, String) crumb, {required int index, required bool isLast}) {
    final p = context.palette;
    final (label, path) = crumb;
    return PixelTactile(
      onTap: () => files.navigate(path),
      semanticLabel: label,
      builder: (context, _, _) => PrivacyBlur(
        active: index > 0 && files.privacyBlur,
        radius: 6,
        child: Container(
          height: 30,
          padding: const EdgeInsets.symmetric(horizontal: 12),
          alignment: Alignment.center,
          decoration: ShapeDecoration(color: isLast ? p.primaryContainer : p.surfaceContainer, shape: const StadiumBorder()),
          child: Text(label, style: PixelType.labelMedium.copyWith(color: isLast ? p.onPrimaryContainer : p.onSurface)),
        ),
      ),
    );
  }

  Widget _searchPill(FilesStore files) {
    final p = context.palette;
    return Container(
      width: 220,
      height: 36,
      padding: const EdgeInsets.symmetric(horizontal: 14),
      decoration: ShapeDecoration(color: p.surfaceContainerLow, shape: const StadiumBorder()),
      child: Row(
        children: [
          PixelIcon('search', size: 17, color: p.onSurfaceVariant),
          const SizedBox(width: 8),
          Expanded(
            // TextField needs a Material ancestor; the workspace has none.
            child: Material(
              type: MaterialType.transparency,
              child: TextField(
                controller: _search,
                style: PixelType.bodyMedium.copyWith(color: p.onSurface),
                decoration: InputDecoration(
                  isCollapsed: true,
                  border: InputBorder.none,
                  hintText: 'Search files…',
                  hintStyle: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant),
                ),
                onChanged: files.setFilter,
              ),
            ),
          ),
          if (files.filter.isNotEmpty) ...[
            const SizedBox(width: 8),
            PixelTactile(
              onTap: () {
                _search.clear();
                files.setFilter('');
              },
              focusShape: FocusShape.circle,
              semanticLabel: 'Clear search',
              builder: (context, _, _) => PixelIcon('close', size: 15, color: p.onSurfaceVariant),
            ),
          ],
        ],
      ),
    );
  }

  static String _sortLabel(SortKey k) => switch (k) {
    SortKey.name => 'Name',
    SortKey.size => 'Size',
    SortKey.modified => 'Modified',
  };

  Widget _sortMenu(FilesStore files) {
    final p = context.palette;
    return Builder(
      builder: (anchor) => PixelTactile(
        onTap: () => showFilesMenuBelow(anchor, [
          for (final k in SortKey.values)
            FilesMenuItem(files.sortKey == k ? '${_sortLabel(k)} (${files.ascending ? '↑' : '↓'})' : _sortLabel(k), () => files.toggleSort(k)),
        ]),
        semanticLabel: 'Sort by ${_sortLabel(files.sortKey)}',
        builder: (context, _, _) => Container(
          height: 36,
          padding: const EdgeInsets.symmetric(horizontal: 12),
          decoration: ShapeDecoration(color: p.surfaceContainer, shape: const StadiumBorder()),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              PixelIcon('swap_vert', size: 17, color: p.onSurface),
              const SizedBox(width: 5),
              Text(_sortLabel(files.sortKey), style: PixelType.labelMedium.copyWith(color: p.onSurface)),
            ],
          ),
        ),
      ),
    );
  }

  Widget _refreshButton(bool active, VoidCallback onRefresh) {
    final p = context.palette;
    return Tooltip(
      message: 'Refresh',
      waitDuration: const Duration(milliseconds: 600),
      child: Opacity(
        opacity: active ? 1 : 0.45,
        child: PixelIconCircle(
          'refresh',
          size: 36,
          iconSize: 18,
          weight: IconWeight.regular,
          color: p.surfaceContainer,
          hoverColor: p.surfaceContainer,
          tooltip: 'Refresh',
          onPressed: active ? onRefresh : null,
        ),
      ),
    );
  }

  Widget _browseContent(FilesStore files, bool active) {
    final p = context.palette;
    if (!active) {
      return const PixelEmptyState(icon: 'link_off', title: 'Phone Not Connected', message: 'Connect your phone from Home to browse its storage.');
    }
    if (files.isLoading && files.entries.isEmpty) return const FilesLoading('Loading folder…');
    final error = files.error;
    if (error != null) {
      return Center(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            PixelIcon('warning', size: 32, filled: true, color: p.error),
            const SizedBox(height: 12),
            Text(
              error,
              textAlign: TextAlign.center,
              style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant),
            ),
            const SizedBox(height: 12),
            PixelPillButton('Retry', icon: 'refresh', role: PillRole.tonal, height: 36, onPressed: files.refresh),
          ],
        ),
      );
    }
    final entries = files.visibleEntries;
    if (entries.isEmpty) {
      final searching = files.filter.isNotEmpty;
      return PixelEmptyState(
        icon: 'folder',
        title: searching ? 'No Matching Files' : 'Empty Folder',
        message: searching ? 'Try a different search query.' : 'Drop files anywhere here or tap Upload to send files to your phone.',
      );
    }
    return ListView.builder(
      // Clears both the FAB row and the floating nav pill.
      padding: const EdgeInsets.only(bottom: floatingNavClearance + 72),
      itemCount: entries.length,
      itemBuilder: (context, i) {
        final item = entries[i];
        return Padding(
          key: ValueKey(item.path),
          padding: EdgeInsets.only(top: i > 0 ? 2 : 0),
          child: GestureDetector(
            onSecondaryTapUp: (d) => showFilesMenuAt(context, d.globalPosition, _fileMenu(item)),
            child: PixelGroupRow(
              position: SegmentPosition.of(i, entries.length),
              useHighestOnHover: true,
              padding: const EdgeInsets.fromLTRB(16, 12, 14, 12),
              child: _fileRow(files, item),
            ),
          ),
        );
      },
    );
  }

  Widget _fileRow(FilesStore files, rf.PhoneFile item) {
    final p = context.palette;
    final meta = PixelType.numeric(12, weight: 400).copyWith(color: p.onSurfaceVariant);
    final modified = DateTime.fromMillisecondsSinceEpoch(item.mtimeMs.toInt());
    return Row(
      children: [
        // Double-click target: the tile and the text (the trailing buttons keep their own taps).
        Expanded(
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap: () => _openItem(item),
            child: Row(
              children: [
                Container(
                  width: 40,
                  height: 40,
                  decoration: ShapeDecoration(color: item.isDir ? p.primaryContainer.withValues(alpha: 0.20) : p.surfaceContainerLow, shape: squircle(12)),
                  child: Center(
                    child: PixelIcon(
                      item.isDir ? 'folder' : fileIconName(item.mime),
                      size: 20,
                      filled: item.isDir,
                      color: item.isDir ? p.primaryContainer : p.onSurfaceVariant,
                    ),
                  ),
                ),
                const SizedBox(width: 14),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      PrivacyBlur(
                        active: files.privacyBlur,
                        radius: 6,
                        child: Text(
                          item.name,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: PixelType.labelLarge.copyWith(color: p.onSurface),
                        ),
                      ),
                      const SizedBox(height: 2),
                      Row(
                        children: [
                          Text(item.isDir ? 'Folder' : formatBytes(item.size.toInt()), style: meta),
                          const SizedBox(width: 8),
                          Text('·', style: meta.copyWith(color: p.outline)),
                          const SizedBox(width: 8),
                          Flexible(
                            child: Text(mediumDateTime(modified), maxLines: 1, overflow: TextOverflow.ellipsis, style: meta),
                          ),
                        ],
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
        const SizedBox(width: 36),
        if (item.isDir)
          PixelPillButton('Open', icon: 'folder_open', role: PillRole.surface, height: 30, onPressed: () => files.navigate(item.path))
        else
          PixelPillButton('Download', icon: 'download', role: PillRole.surface, height: 30, onPressed: () => _download(item)),
        const SizedBox(width: 6),
        Builder(
          builder: (anchor) => PixelIconCircle(
            'more_vert',
            size: 30,
            iconSize: 17,
            weight: IconWeight.regular,
            color: p.surfaceContainerLow,
            hoverColor: p.surfaceContainerLow,
            iconColor: p.onSurfaceVariant,
            tooltip: 'More',
            onPressed: () => showFilesMenuBelow(anchor, _fileMenu(item)),
          ),
        ),
      ],
    );
  }

  // MARK: - Media mode

  Widget _mediaUtilityBar(FilesStore files, bool active) {
    final p = context.palette;
    return Row(
      children: [
        if (files.mediaTotal > 0) Text('${files.mediaTotal} items', style: PixelType.numeric(13, weight: 500).copyWith(color: p.onSurfaceVariant)),
        const Spacer(),
        _searchPill(files),
        const SizedBox(width: 10),
        _refreshButton(active, files.loadMedia),
      ],
    );
  }

  Widget _mediaContent(FilesStore files, bool active) {
    if (!active) {
      return const PixelEmptyState(icon: 'link_off', title: 'Phone Not Connected', message: 'Connect your phone to browse media.');
    }
    if (files.isLoadingMedia) return const FilesLoading('Loading media…');
    final items = files.media;
    if (items.isEmpty) {
      return const PixelEmptyState(icon: 'photo', title: 'No Media Found', message: 'No items in this category.');
    }
    return LayoutBuilder(
      builder: (context, c) {
        final (n, colW) = adaptiveColumns(c.maxWidth);
        final gridW = colW * n + 14 * (n - 1);
        final rows = (items.length + n - 1) ~/ n;
        return ListView.builder(
          padding: const EdgeInsets.only(bottom: floatingNavClearance),
          itemCount: rows,
          itemBuilder: (context, r) => Padding(
            padding: EdgeInsets.only(top: r > 0 ? 14 : 0),
            child: Center(
              child: SizedBox(
                width: gridW,
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    for (var j = r * n; j < (r + 1) * n && j < items.length; j++) ...[
                      if (j > r * n) const SizedBox(width: 14),
                      SizedBox(width: colW, child: _mediaCard(files, items[j])),
                    ],
                  ],
                ),
              ),
            ),
          ),
        );
      },
    );
  }

  Widget _mediaCard(FilesStore files, rf.PhoneFile item) {
    final p = context.palette;
    final thumb = files.thumbnail(item.path);
    final placeholder = ColoredBox(
      color: p.surfaceContainerLow,
      child: Center(child: PixelIcon(fileIconName(item.mime), size: 28, color: p.onSurfaceVariant)),
    );
    return GestureDetector(
      key: ValueKey(item.path),
      onDoubleTap: () => _download(item),
      onSecondaryTapUp: (d) => showFilesMenuAt(context, d.globalPosition, _mediaMenu(item)),
      // Keyboard: Return / Space downloads, like a double-click.
      child: FocusableActionDetector(
        shortcuts: const {SingleActivator(LogicalKeyboardKey.space): ActivateIntent(), SingleActivator(LogicalKeyboardKey.enter): ActivateIntent()},
        actions: {ActivateIntent: CallbackAction<ActivateIntent>(onInvoke: (_) => _download(item))},
        child: Container(
          padding: const EdgeInsets.all(10),
          decoration: ShapeDecoration(color: p.surfaceContainer, shape: squircle(24)),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              PrivacyBlur(
                active: files.privacyBlur,
                radius: 12,
                child: ClipRSuperellipse(
                  borderRadius: BorderRadius.circular(20),
                  child: SizedBox(
                    height: 120,
                    child: thumb == null ? placeholder : Image.memory(thumb, fit: BoxFit.cover, gaplessPlayback: true, errorBuilder: (_, _, _) => placeholder),
                  ),
                ),
              ),
              const SizedBox(height: 8),
              Padding(
                padding: const EdgeInsets.symmetric(horizontal: 4),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    PrivacyBlur(
                      active: files.privacyBlur,
                      radius: 6,
                      child: Text(
                        item.name,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: PixelType.labelMedium.copyWith(color: p.onSurface),
                      ),
                    ),
                    const SizedBox(height: 2),
                    Text(formatBytes(item.size.toInt()), style: PixelType.numeric(11, weight: 400).copyWith(color: p.onSurfaceVariant)),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
