// Apps: the phone's installed apps with icons (lazy, memory cache), search, All / User / System / Running,
// open on the phone, force stop (confirmed), open in its own window, details, uninstall (confirmed; system apps
// and the companion are refused honestly) and Install APK through the host's file dialog. Every package name is
// checked with isValidPackageName before it is sent anywhere.

import 'dart:async';
import 'dart:typed_data';

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../../core/failure_copy.dart';
import '../../shell/page.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../../ui/pixel/buttons.dart';
import '../../ui/pixel/controls.dart';
import '../../ui/pixel/surfaces.dart';
import '../files/files_common.dart';
import 'app_card.dart';

enum AppsFilter {
  all('All'),
  user('User'),
  system('System'),
  running('Running');

  const AppsFilter(this.label);

  final String label;

  bool accepts(AppEntry a) => switch (this) {
    all => true,
    user => a.isSystem == false,
    system => a.isSystem == true,
    running => a.isRunning == true,
  };
}

/// The companion cannot remove itself through Conduit.
const companionPackage = 'com.conduit.companion';

class AppsPage extends StatefulWidget {
  const AppsPage({super.key});

  @override
  State<AppsPage> createState() => _AppsPageState();
}

class _AppsPageState extends State<AppsPage> {
  late final ConduitEnv _env;
  final _search = TextEditingController();
  AppsFilter _filter = AppsFilter.all;
  final Map<String, Uint8List?> _icons = {};
  final Set<String> _iconsLoading = {};
  final Map<String, AppOperation> _ops = {};
  StreamSubscription<AppOperation>? _opsSub;
  bool _refreshing = false;

  @override
  void initState() {
    super.initState();
    _env = context.envRead;
    _opsSub = _env.api.appOperations.listen(_onOp);
  }

  @override
  void dispose() {
    _opsSub?.cancel();
    _search.dispose();
    super.dispose();
  }

  String _label(String? pkg) => [...?_env.apps.value].where((a) => a.packageName == pkg).firstOrNull?.label ?? 'the app';

  void _onOp(AppOperation op) {
    if (!mounted) return;
    setState(() => op.state == AppOperationState.running ? _ops[op.id] = op : _ops.remove(op.id));
    // Launch, stop and uninstall report through their own call; an install finishes later, on this stream.
    if (op.kind != AppOperationKind.install) return;
    if (op.state == AppOperationState.done) _env.messages.success(op.packageName == null ? 'App installed' : 'Installed ${_label(op.packageName)}');
    if (op.state == AppOperationState.failed) _env.messages.failure(ConduitFailure(op.failure ?? FailureCode.internal, ''));
  }

  /// Refuses a package name the contract would not accept, with a plain reason.
  bool _valid(AppEntry a) {
    if (isValidPackageName(a.packageName)) return true;
    _env.messages.show(const AppMessage('Conduit will not act on this app', tone: MessageTone.warning, hint: 'Its package name is not a valid Android package name.'));
    return false;
  }

  Uint8List? _icon(AppEntry a) {
    if (!a.hasIcon || !isValidPackageName(a.packageName)) return null;
    if (_icons.containsKey(a.packageName)) return _icons[a.packageName];
    if (_iconsLoading.add(a.packageName)) {
      _env.api.appIcon(a.packageName).then((b) => b, onError: (Object _) => null).then((b) {
        if (mounted) setState(() => _icons[a.packageName] = b);
      });
    }
    return null;
  }

  Future<void> _refresh() async {
    if (_refreshing) return;
    setState(() => _refreshing = true);
    await _env.messages.run(() => _env.api.listApps(refresh: true));
    await _env.apps.refresh();
    if (mounted) setState(() => _refreshing = false);
  }

  Future<void> _launch(AppEntry a) async {
    if (_valid(a)) await _env.messages.run(() => _env.api.launchApp(a.packageName), done: 'Opened ${a.label} on the phone');
  }

  Future<void> _stop(AppEntry a) async {
    if (!_valid(a)) return;
    final ok = await confirmAction(
      context,
      title: 'Force stop ${a.label}?',
      message: 'The app closes on the phone at once. Anything not saved in it may be lost.',
      action: 'Force stop',
      icon: 'stop_circle',
    );
    if (ok) await _env.messages.run(() => _env.api.stopApp(a.packageName), done: 'Stopped ${a.label}');
  }

  Future<void> _window(AppEntry a) async {
    if (_valid(a)) await _env.messages.run(() => _env.api.openAppWindow(a.packageName), done: 'Opening ${a.label} in its own window');
  }

  /// Why [a] cannot be uninstalled from here, or null.
  static String? uninstallBlock(AppEntry a) {
    if (a.packageName == companionPackage) return 'This is Conduit’s phone app. Uninstall it on the phone itself.';
    if (a.isSystem == true) return 'System apps cannot be uninstalled. You can turn them off in the phone’s settings.';
    return null;
  }

  Future<void> _uninstall(AppEntry a) async {
    if (!_valid(a)) return;
    final block = uninstallBlock(a);
    if (block != null) return _env.messages.show(AppMessage('${a.label} cannot be uninstalled', tone: MessageTone.warning, hint: block));
    final ok = await confirmAction(
      context,
      title: 'Uninstall ${a.label}?',
      message: '${a.label} (${a.packageName}) and its data are removed from the phone. This cannot be undone.',
      action: 'Uninstall',
    );
    if (ok) await _env.messages.run(() => _env.api.uninstallApp(a.packageName), done: 'Uninstalled ${a.label}');
  }

  Future<void> _details(AppEntry a) async {
    if (!_valid(a)) return;
    AppDetails? d;
    if (!await _env.messages.run(() async => d = await _env.api.appDetails(a.packageName)) || !mounted) return;
    final action = await showAppDetails(context, app: a, details: d!, icon: _icons[a.packageName], uninstallBlock: uninstallBlock(a));
    if (action == AppDetailsAction.uninstall && mounted) await _uninstall(a);
  }

  Future<void> _installApk() async {
    await _env.messages.run(() async {
      final path = await _env.api.pickFile(const FileDialogRequest(title: 'Install an app on the phone', extensions: ['apk']));
      if (path == null) return;
      if (!path.toLowerCase().endsWith('.apk')) throw const ConduitFailure(FailureCode.invalidArgument, 'Choose an .apk file.');
      await _env.api.installApk(path);
    });
  }

  String _opText(AppOperation op) => switch (op.kind) {
    AppOperationKind.install => 'Installing the app on the phone…',
    AppOperationKind.uninstall => 'Uninstalling ${_label(op.packageName)}…',
    AppOperationKind.stop => 'Stopping ${_label(op.packageName)}…',
    AppOperationKind.launch => 'Opening ${_label(op.packageName)}…',
  };

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    return ListenableBuilder(
      listenable: Listenable.merge([env.session, env.apps]),
      builder: (context, _) {
        final apps = [...?env.apps.value]..sort((a, b) => a.label.toLowerCase().compareTo(b.label.toLowerCase()));
        final running = apps.where((a) => a.isRunning == true).length;
        final installing = _ops.values.any((o) => o.kind == AppOperationKind.install);
        return ConduitPage(
          title: 'Apps',
          subtitle: env.online && env.apps.value != null ? '${apps.length} installed · $running running' : null,
          scroll: false,
          actions: [
            if (env.online) ...[
              PixelPillButton(_refreshing ? 'Refreshing…' : 'Refresh', icon: 'refresh', enabled: !_refreshing, onPressed: _refresh),
              PixelPillButton(installing ? 'Installing…' : 'Install APK', icon: 'upload_file', role: PillRole.primary, enabled: !installing, onPressed: _installApk),
            ],
          ],
          children: [
            Expanded(
              child: env.online ? _body(apps, running) : const SingleChildScrollView(child: OfflineState(what: 'your phone’s apps')),
            ),
          ],
        );
      },
    );
  }

  Widget _body(List<AppEntry> all, int running) {
    final env = context.env;
    if (env.apps.value == null) {
      if (env.apps.error != null) {
        return Align(
          alignment: Alignment.topCenter,
          child: FailureState(failure: env.apps.error!, onRetry: env.apps.refresh),
        );
      }
      return const LoadingState(label: 'Reading the phone’s apps…');
    }
    final q = _search.text.trim().toLowerCase();
    final apps = all.where((a) => _filter.accepts(a) && (q.isEmpty || a.label.toLowerCase().contains(q) || a.packageName.toLowerCase().contains(q))).toList();
    String count(AppsFilter f) => '${all.where(f.accepts).length}';
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Row(
          children: [
            Expanded(
              child: PillTextField(controller: _search, hint: 'Search apps or package names', icon: 'search', onChanged: (_) => setState(() {}), onClear: () => setState(_search.clear)),
            ),
            const SizedBox(width: 12),
            for (final f in AppsFilter.values) ...[const SizedBox(width: 6), PixelFilterChip(f.label, badge: count(f), selected: _filter == f, onTap: () => setState(() => _filter = f))],
          ],
        ),
        for (final op in _ops.values) ...[const SizedBox(height: 12), _OpBanner(text: _opText(op))],
        const SizedBox(height: 16),
        Expanded(
          child: apps.isEmpty
              ? SingleChildScrollView(
                  child: PixelEmptyState(
                    icon: 'apps',
                    title: q.isNotEmpty ? 'No matching apps' : (all.isEmpty ? 'No apps found' : 'No ${_filter.label.toLowerCase()} apps'),
                    message: q.isNotEmpty ? 'Try another name or package.' : (all.isEmpty ? 'Refresh to read the list from the phone again.' : 'Choose All to see every app.'),
                  ),
                )
              : LayoutBuilder(
                  builder: (context, c) {
                    const gap = 14.0, min = 300.0;
                    final n = ((c.maxWidth + gap) / (min + gap)).floor().clamp(1, 8);
                    final w = (c.maxWidth - gap * (n - 1)) / n;
                    final rows = (apps.length + n - 1) ~/ n;
                    return ListView.builder(
                      padding: const EdgeInsets.only(bottom: 8),
                      itemCount: rows,
                      itemBuilder: (context, r) => Padding(
                        padding: EdgeInsets.only(top: r > 0 ? gap : 0),
                        child: Row(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            for (var j = r * n; j < (r + 1) * n && j < apps.length; j++) ...[
                              if (j > r * n) const SizedBox(width: gap),
                              SizedBox(
                                width: w,
                                child: AppCard(
                                  key: ValueKey(apps[j].packageName),
                                  app: apps[j],
                                  icon: _icon(apps[j]),
                                  busy: _ops.values.any((o) => o.packageName == apps[j].packageName),
                                  onLaunch: () => _launch(apps[j]),
                                  onStop: () => _stop(apps[j]),
                                  onWindow: () => _window(apps[j]),
                                  onDetails: () => _details(apps[j]),
                                ),
                              ),
                            ],
                          ],
                        ),
                      ),
                    );
                  },
                ),
        ),
      ],
    );
  }
}

class _OpBanner extends StatelessWidget {
  const _OpBanner({required this.text});

  final String text;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Semantics(
      liveRegion: true,
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 10),
        decoration: ShapeDecoration(color: p.secondaryContainer, shape: squircle(18)),
        child: Row(
          children: [
            PixelIcon('schedule', size: 18, color: p.onSecondaryContainer),
            const SizedBox(width: 10),
            Expanded(
              child: Text(text, style: PixelType.bodyMedium.copyWith(color: p.onSecondaryContainer)),
            ),
          ],
        ),
      ),
    );
  }
}
