// Port of UI/AppsView.swift (docs/mac-design-spec.md "Apps"): Ctrl/Cmd+K search pill with Install APK
// beside it, filter chips (All / User Apps / System Apps / Running), Refresh pill, adaptive card grid,
// Open in Window / Phone, a More menu (App Info, Uninstall…) also on right-click.
// Only app names and packages are shown in notices; nothing here logs app data or errors.

import 'dart:io' show Platform;
import 'dart:math' as math;

import 'package:file_selector/file_selector.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:material_ui/material_ui.dart'
    show
        showDialog,
        showMenu,
        Dialog,
        Material,
        MaterialType,
        TextField,
        InputDecoration,
        InputBorder,
        CircularProgressIndicator,
        PopupMenuItem,
        PopupMenuDivider,
        PopupMenuEntry;

import '../../app/app_catalog.dart' show isValidPackage;
import '../../app/env.dart';
import '../../src/rust/api/apps.dart' show PhoneApp;
import '../../src/rust/api/phone_apps.dart' as phone;
import '../../src/rust/api/types.dart';
import '../../theme/palette.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../pixel/buttons.dart';
import '../pixel/controls.dart';
import '../pixel/surfaces.dart';
import '../shell/nav_pill.dart';
import 'apps/app_card.dart';

const _companionPackage = 'com.conduit.companion';

enum _Filter {
  all('All'),
  user('User Apps'),
  system('System Apps'),
  running('Running');

  const _Filter(this.title);
  final String title;
}

enum _MenuAction { appInfo, uninstall }

class AppsScreen extends StatefulWidget {
  const AppsScreen({super.key});

  @override
  State<AppsScreen> createState() => _AppsScreenState();
}

class _AppsScreenState extends State<AppsScreen> {
  final _search = TextEditingController();
  final _searchFocus = FocusNode();
  _Filter _filter = _Filter.all;
  String? _actionError;

  /// Progress or result of App Info / Uninstall / Install (no app content, just names).
  String? _actionNotice;
  final Set<String> _busyPackages = {};
  String? _installingName;

  /// The catalog error the user dismissed; the next refresh shows catalog errors again.
  String? _dismissedCatalogError;


  bool get _isMac => Platform.isMacOS;

  @override
  void initState() {
    super.initState();
    HardwareKeyboard.instance.addHandler(_onKey);
    _search.addListener(_onSearchChanged);
    // refresh() notifies synchronously, so it can't run during the first build.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      final env = AppEnv.read(context);
      final cat = env.appCatalog;
      if ((cat.apps.isEmpty || !cat.includesSystemApps) && env.tunnel.isActive && !cat.isLoading) {
        cat.refresh(device: env.tunnel.phone?.model);
      }
    });
  }

  @override
  void dispose() {
    HardwareKeyboard.instance.removeHandler(_onKey);
    _search.removeListener(_onSearchChanged);
    _search.dispose();
    _searchFocus.dispose();
    super.dispose();
  }

  void _onSearchChanged() => setState(() {});

  /// Ctrl+K (Cmd+K on macOS) focuses the search field.
  bool _onKey(KeyEvent e) {
    if (e is! KeyDownEvent || e.logicalKey != LogicalKeyboardKey.keyK) return false;
    final kb = HardwareKeyboard.instance;
    final mod = _isMac ? kb.isMetaPressed : kb.isControlPressed;
    if (!mod || kb.isAltPressed || kb.isShiftPressed) return false;
    if (!mounted || !(ModalRoute.of(context)?.isCurrent ?? true)) return false;
    _searchFocus.requestFocus();
    return true;
  }

  // MARK: - Derived lists

  /// An App Window is open (or opening) for the app.
  bool _isRunning(PhoneApp a) => AppEnv.read(context).pc.appWindows.isOpen(a.package);

  List<PhoneApp> _filtered(List<PhoneApp> apps) {
    final list = switch (_filter) {
      _Filter.all => apps,
      _Filter.user => apps.where((a) => !a.isSystem).toList(),
      _Filter.system => apps.where((a) => a.isSystem).toList(),
      _Filter.running => apps.where(_isRunning).toList(),
    };
    final q = _search.text.toLowerCase();
    if (q.isEmpty) return list;
    return list.where((a) => a.label.toLowerCase().contains(q) || a.package.toLowerCase().contains(q)).toList();
  }

  String? _chipCount(_Filter f, List<PhoneApp> apps, int running) {
    if (apps.isEmpty) return null;
    return switch (f) {
      _Filter.all => '${apps.length}',
      _Filter.user => '${apps.where((a) => !a.isSystem).length}',
      _Filter.system => '${apps.where((a) => a.isSystem).length}',
      _Filter.running => '$running',
    };
  }

  // MARK: - Build

  @override
  Widget build(BuildContext context) {
    final env = AppEnv.of(context);
    final cat = env.appCatalog;
    final p = context.palette;
    if (cat.isLoading) _dismissedCatalogError = null;
    final catalogError = cat.lastError == _dismissedCatalogError ? null : cat.lastError;
    final error = _actionError ?? env.pc.appWindows.lastError ?? catalogError;
    final running = cat.apps.where(_isRunning).length;

    return Padding(
      padding: const EdgeInsets.fromLTRB(28, 20, 28, 0),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          _header(env, p, running),
          const SizedBox(height: 18),
          _searchAndFilterRow(p, cat.apps, running),
          if (error != null) ...[
            const SizedBox(height: 18),
            PixelBanner(
              message: error,
              tone: BannerTone.error,
              action: 'Dismiss',
              onAction: () => setState(() {
                _actionError = null;
                env.pc.appWindows.clearError();
                if (catalogError != null) _dismissedCatalogError = catalogError;
              }),
            ),
          ] else if (_actionNotice != null) ...[
            const SizedBox(height: 18),
            _noticeBanner(p, _actionNotice!),
          ],
          const SizedBox(height: 18),
          Expanded(child: _content(env, p)),
        ],
      ),
    );
  }

  Widget _header(AppEnv env, PixelPalette p, int running) {
    final cat = env.appCatalog;
    return Row(
      children: [
        Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          mainAxisSize: MainAxisSize.min,
          children: [
            Text('Apps', style: PixelType.headlineMedium.copyWith(color: p.onSurface)),
            const SizedBox(height: 4),
            Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                Text('${cat.apps.length} installed', style: PixelType.numeric(13).copyWith(color: p.onSurfaceVariant)),
                const SizedBox(width: 6),
                Text('·', style: PixelType.bodyMedium.copyWith(color: p.outline)),
                const SizedBox(width: 6),
                Text('$running running', style: PixelType.numeric(13).copyWith(color: running > 0 ? p.primary : p.onSurfaceVariant)),
              ],
            ),
          ],
        ),
        const Spacer(),
        if (cat.isLoading) ...[_spinner(p), const SizedBox(width: 12)],
        PixelPillButton(
          'Refresh',
          icon: 'refresh',
          role: PillRole.tonal,
          height: 38,
          enabled: env.tunnel.isActive && !cat.isLoading,
          onPressed: () {
            setState(() => _actionError = null);
            cat.refresh(device: env.tunnel.phone?.model);
          },
        ),
      ],
    );
  }

  Widget _searchAndFilterRow(PixelPalette p, List<PhoneApp> apps, int running) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Row(
          children: [
            Expanded(child: _searchField(p)),
            const SizedBox(width: 10),
            PixelPillButton(
              _installingName == null ? 'Install APK' : 'Installing…',
              icon: 'upload_file',
              role: PillRole.primary,
              height: 44,
              enabled: _installingName == null,
              tooltip: 'Install or update an .apk on the phone (needs USB or Wireless scrcpy)',
              onPressed: _chooseApkAndInstall,
            ),
          ],
        ),
        const SizedBox(height: 12),
        Wrap(
          spacing: 8,
          runSpacing: 8,
          children: [
            for (final f in _Filter.values)
              PixelFilterChip(
                f.title,
                badge: _chipCount(f, apps, running),
                selected: _filter == f,
                onTap: () => setState(() => _filter = f),
              ),
          ],
        ),
      ],
    );
  }

  Widget _searchField(PixelPalette p) {
    return Container(
      height: 44,
      padding: const EdgeInsets.symmetric(horizontal: 16),
      decoration: ShapeDecoration(color: p.surfaceContainerLow, shape: const StadiumBorder()),
      child: Row(
        children: [
          PixelIcon('search', size: 19, color: p.onSurfaceVariant),
          const SizedBox(width: 10),
          Expanded(
            // TextField needs a Material ancestor; the workspace has none (no Scaffold).
            child: Material(
              type: MaterialType.transparency,
              child: TextField(
                controller: _search,
                focusNode: _searchFocus,
                style: PixelType.bodyMedium.copyWith(color: p.onSurface),
                cursorColor: p.primary,
                decoration: InputDecoration(
                  isCollapsed: true,
                  border: InputBorder.none,
                  hintText: 'Search installed apps or packages…',
                  hintStyle: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant),
                ),
              ),
            ),
          ),
          if (_search.text.isNotEmpty) ...[
            const SizedBox(width: 10),
            PixelIconCircle(
              'close',
              size: 24,
              iconSize: 16,
              color: const Color(0x00000000),
              hoverColor: const Color(0x00000000),
              iconColor: p.onSurfaceVariant,
              tooltip: 'Clear search',
              onPressed: _search.clear,
            ),
          ],
          const SizedBox(width: 10),
          Container(
            padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
            decoration: ShapeDecoration(color: p.surfaceContainerHigh, shape: squircle(8)),
            child: Text(_isMac ? '⌘K' : 'Ctrl K', style: PixelType.numeric(11, weight: 600).copyWith(color: p.onSurfaceVariant)),
          ),
        ],
      ),
    );
  }

  Widget _noticeBanner(PixelPalette p, String message) {
    final busy = _installingName != null || _busyPackages.isNotEmpty;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 10),
      decoration: ShapeDecoration(color: p.surfaceContainerHigh, shape: squircle(18)),
      child: Row(
        children: [
          busy ? _spinner(p) : PixelIcon('info', size: 18, color: p.primary),
          const SizedBox(width: 10),
          Expanded(
            child: Text(message, style: PixelType.bodyMedium.copyWith(color: p.onSurface)),
          ),
          const SizedBox(width: 10),
          PixelPillButton('Dismiss', role: PillRole.surface, height: 30, onPressed: () => setState(() => _actionNotice = null)),
        ],
      ),
    );
  }

  Widget _spinner(PixelPalette p, {double size = 16}) => SizedBox(
    width: size,
    height: size,
    child: CircularProgressIndicator(strokeWidth: size > 20 ? 3 : 2, color: p.onSurfaceVariant),
  );

  // MARK: - Grid

  Widget _content(AppEnv env, PixelPalette p) {
    final cat = env.appCatalog;
    const clearance = EdgeInsets.only(bottom: floatingNavClearance);
    if (!env.tunnel.isActive && cat.apps.isEmpty) {
      return const Padding(
        padding: clearance,
        child: PixelEmptyState(icon: 'link_off', title: 'Phone Not Connected', message: 'Connect your phone to load installed apps.'),
      );
    }
    if (cat.isLoading && cat.apps.isEmpty) {
      return Padding(
        padding: clearance,
        child: Center(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              _spinner(p, size: 28),
              const SizedBox(height: 12),
              Text('Loading phone apps…', style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
            ],
          ),
        ),
      );
    }
    final apps = _filtered(cat.apps);
    if (apps.isEmpty) {
      final searching = _search.text.isNotEmpty;
      return Padding(
        padding: clearance,
        child: PixelEmptyState(
          icon: 'apps',
          title: searching ? 'No Matching Apps' : 'No Apps Found',
          message: searching ? 'Try a different search term.' : 'Tap Refresh to load phone apps.',
        ),
      );
    }

    // SwiftUI GridItem(.adaptive(minimum: 250, maximum: 320), spacing: 14): as many columns as fit at the
    // minimum width, each column capped at the maximum, the grid centred.
    const minW = 250.0, maxW = 320.0, gap = 14.0;
    return LayoutBuilder(
      builder: (context, c) {
        final w = c.maxWidth;
        final n = math.max(1, ((w + gap) / (minW + gap)).floor());
        final colW = math.min(maxW, (w - gap * (n - 1)) / n);
        final rows = (apps.length + n - 1) ~/ n;
        return ListView.builder(
          padding: clearance,
          itemCount: rows,
          itemBuilder: (context, r) {
            final cells = <Widget>[];
            for (var i = 0; i < n; i++) {
              if (i > 0) cells.add(const SizedBox(width: gap));
              final idx = r * n + i;
              cells.add(SizedBox(width: colW, child: idx < apps.length ? _card(env, apps[idx]) : null));
            }
            return Padding(
              padding: EdgeInsets.only(top: r == 0 ? 0 : gap),
              child: Row(mainAxisAlignment: MainAxisAlignment.center, crossAxisAlignment: CrossAxisAlignment.start, children: cells),
            );
          },
        );
      },
    );
  }

  Widget _card(AppEnv env, PhoneApp app) {
    return AppCard(
      key: ValueKey(app.package),
      app: app,
      icon: env.appCatalog.icons[app.package],
      running: _isRunning(app),
      windowPhase: env.pc.appWindows.phase(app.package),
      canOpenInWindow: env.scrcpy.isAvailable && isValidPackage(app.package),
      onOpenInWindow: () {
        setState(() => _actionError = null);
        env.pc.appWindows.toggle(package: app.package, label: app.label);
      },
      canOpenOnPhone: isValidPackage(app.package),
      onOpenOnPhone: () => _openOnPhone(app),
      onMore: (anchor) {
        final overlay = Overlay.of(context).context.findRenderObject();
        final box = anchor.findRenderObject();
        if (overlay is! RenderBox || box is! RenderBox) return;
        final rect = Rect.fromPoints(
          box.localToGlobal(Offset(0, box.size.height + 4), ancestor: overlay),
          box.localToGlobal(box.size.bottomRight(const Offset(0, 4)), ancestor: overlay),
        );
        _showAppMenu(app, RelativeRect.fromRect(rect, Offset.zero & overlay.size));
      },
      onSecondaryTap: (global) {
        final overlay = Overlay.of(context).context.findRenderObject();
        if (overlay is! RenderBox) return;
        final local = overlay.globalToLocal(global);
        _showAppMenu(app, RelativeRect.fromRect(local & Size.zero, Offset.zero & overlay.size));
      },
    );
  }

  // MARK: - More menu (App Info, Uninstall…)

  String _uninstallTitle(PhoneApp app) {
    if (app.package == _companionPackage) return 'Uninstall (Conduit companion)';
    return app.isSystem ? 'Uninstall (system app)' : 'Uninstall…';
  }

  bool _canUninstall(PhoneApp app) => !app.isSystem && app.package != _companionPackage && isValidPackage(app.package);

  Future<void> _showAppMenu(PhoneApp app, RelativeRect position) async {
    final p = context.palette;
    final busy = _busyPackages.contains(app.package);
    PopupMenuItem<_MenuAction> item(_MenuAction value, String icon, String title, bool enabled, Color fg) {
      return PopupMenuItem<_MenuAction>(
        value: value,
        enabled: enabled,
        height: 36,
        padding: const EdgeInsets.symmetric(horizontal: 14),
        child: Opacity(
          opacity: enabled ? 1 : 0.45,
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              PixelIcon(icon, size: 18, color: fg),
              const SizedBox(width: 10),
              Text(title, style: PixelType.bodyMedium.copyWith(color: fg)),
            ],
          ),
        ),
      );
    }

    final canUninstall = _canUninstall(app);
    final picked = await showMenu<_MenuAction>(
      context: context,
      position: position,
      color: p.surfaceContainerHigh,
      surfaceTintColor: const Color(0x00000000),
      elevation: 6,
      shape: squircle(16),
      menuPadding: const EdgeInsets.symmetric(vertical: 6),
      items: <PopupMenuEntry<_MenuAction>>[
        item(_MenuAction.appInfo, 'info', 'App Info', !busy && isValidPackage(app.package), p.onSurface),
        PopupMenuDivider(height: 9, thickness: 1, color: p.outlineVariant),
        item(_MenuAction.uninstall, 'delete', _uninstallTitle(app), !busy && canUninstall, canUninstall ? p.error : p.onSurface),
      ],
    );
    if (!mounted || picked == null) return;
    switch (picked) {
      case _MenuAction.appInfo:
        _openAppInfo(app);
      case _MenuAction.uninstall:
        _confirmUninstall(app);
    }
  }

  // MARK: - Actions

  static String _message(Object e) => e is BridgeError ? e.message : e.toString();

  Future<void> _openAppInfo(PhoneApp app) async {
    final pkg = app.package;
    setState(() {
      _actionError = null;
      _busyPackages.add(pkg);
    });
    try {
      await phone.openAppInfo(pkg: pkg);
      if (mounted) setState(() => _actionNotice = 'Opened App info for ${app.label} on the phone.');
    } catch (e) {
      if (mounted) setState(() => _actionError = _message(e));
    } finally {
      _busyPackages.remove(pkg);
      if (mounted) setState(() {});
    }
  }

  Future<void> _confirmUninstall(PhoneApp app) async {
    final env = AppEnv.read(context);
    final p = context.palette;
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AppEnvScope(
        env: env,
        child: Dialog(
          backgroundColor: p.surfaceContainerHigh,
          shape: RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(28)),
          child: SizedBox(
            width: 400,
            child: Padding(
              padding: const EdgeInsets.all(24),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text('Uninstall ${app.label}?', style: PixelType.titleLarge.copyWith(color: p.onSurface)),
                  const SizedBox(height: 8),
                  Text(
                    "This removes ${app.label} (${app.package}) and its data from the phone. This can't be undone.",
                    style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant),
                  ),
                  const SizedBox(height: 20),
                  Row(
                    mainAxisAlignment: MainAxisAlignment.end,
                    children: [
                      PixelPillButton('Cancel', role: PillRole.tonal, onPressed: () => Navigator.of(ctx).pop(false)),
                      const SizedBox(width: 10),
                      PixelPillButton(
                        'Uninstall',
                        icon: 'delete',
                        role: PillRole.destructive,
                        onPressed: () => Navigator.of(ctx).pop(true),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
    if (ok == true && mounted) await _uninstall(app);
  }

  Future<void> _uninstall(PhoneApp app) async {
    final env = AppEnv.read(context);
    final pkg = app.package;
    setState(() {
      _actionError = null;
      _busyPackages.add(pkg);
      _actionNotice = 'Uninstalling ${app.label}…';
    });
    try {
      await phone.uninstallApp(pkg: pkg);
      if (mounted) setState(() => _actionNotice = 'Uninstalled ${app.label}.');
      env.appCatalog.refresh(device: env.tunnel.phone?.model);
    } catch (e) {
      if (mounted) {
        setState(() {
          _actionNotice = null;
          _actionError = "Couldn't uninstall ${app.label}: ${_message(e)}";
        });
      }
    } finally {
      _busyPackages.remove(pkg);
      if (mounted) setState(() {});
    }
  }

  Future<void> _chooseApkAndInstall() async {
    final env = AppEnv.read(context);
    setState(() => _actionError = null);
    final XFile? file;
    try {
      file = await openFile(
        acceptedTypeGroups: const [
          XTypeGroup(label: 'APK', extensions: ['apk']),
        ],
        confirmButtonText: 'Install',
      );
    } catch (e) {
      if (mounted) setState(() => _actionError = _message(e));
      return;
    }
    if (file == null || !mounted) return;
    final name = file.name;
    setState(() {
      _installingName = name;
      _actionNotice = 'Installing $name on the phone…';
    });
    try {
      await phone.installApk(path: file.path);
      if (mounted) setState(() => _actionNotice = 'Installed $name.');
      env.appCatalog.refresh(device: env.tunnel.phone?.model);
    } catch (e) {
      if (mounted) {
        setState(() {
          _actionNotice = null;
          _actionError = "Couldn't install $name: ${_message(e)}";
        });
      }
    } finally {
      _installingName = null;
      if (mounted) setState(() {});
    }
  }

  Future<void> _openOnPhone(PhoneApp app) async {
    setState(() => _actionError = null);
    try {
      await phone.openAppOnPhone(pkg: app.package);
    } catch (e) {
      if (mounted) setState(() => _actionError = _message(e));
    }
  }
}
