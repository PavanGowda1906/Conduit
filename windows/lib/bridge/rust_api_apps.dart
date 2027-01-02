part of 'rust_conduit_api.dart';

/// D9: the phone's apps. The list and the icons come through the tunnel; open, stop, install and uninstall go
/// through adb on the cable (Rust picks the paired phone and nothing else).
mixin _Apps on _Shared {
  static const _iconBatch = 24;

  final _appsOut = _Out<List<AppEntry>>();
  final _appOpsOut = _Out<AppOperation>();
  List<apps_api.PhoneApp> _appList = const [];

  /// By package and update time, in memory only.
  final Map<(String, int), Future<Uint8List?>> _icons = {};
  final Map<String, Completer<Uint8List?>> _iconQueue = {};
  bool _iconsRunning = false;
  int _appOpCount = 0;

  @override
  Stream<List<AppEntry>> get apps => _appsOut.stream;
  @override
  Stream<AppOperation> get appOperations => _appOpsOut.stream;

  @override
  void _cleared() {
    super._cleared();
    _appList = const [];
    _icons.clear();
    _appsOut.add(const []);
  }

  @override
  void _closed() {
    super._closed();
    _appsOut.close();
    _appOpsOut.close();
  }

  List<AppEntry> get _entries => List.unmodifiable([
        for (final a in _appList) AppEntry(packageName: a.package, label: a.label.isEmpty ? a.package : a.label, versionName: a.versionName.isEmpty ? null : a.versionName, isSystem: a.isSystem, hasIcon: true),
      ]);

  @override
  Future<List<AppEntry>> listApps({bool refresh = false}) => _call(() async {
        _requireOnline();
        if (refresh || _appList.isEmpty) await _readApps();
        return _entries;
      });

  Future<void> _readApps() async {
    final phone = _phoneId;
    final list = await apps_api.listApps(includeSystem: true);
    if (_disposed || phone != _phoneId) return;
    _appList = [...list.where((a) => isValidPackageName(a.package))]..sort((a, b) => a.label.toLowerCase().compareTo(b.label.toLowerCase()));
    _appsOut.add(_entries);
  }

  apps_api.PhoneApp _app(String packageName) {
    if (!isValidPackageName(packageName)) throw const ConduitFailure.invalidArgument();
    return _appList.where((a) => a.package == packageName).firstOrNull ?? (throw const ConduitFailure.notFound());
  }

  @override
  Future<Uint8List?> appIcon(String packageName) async {
    final a = _app(packageName);
    final key = (a.package, a.lastUpdateMs);
    return _icons[key] ??= _queueIcon(a.package).then((png) {
      // Asked again later; the phone may just have been away.
      if (png == null) unawaited(Future(() => _icons.remove(key)));
      return png;
    });
  }

  /// The page asks for one icon at a time; the phone answers many at once.
  Future<Uint8List?> _queueIcon(String package) {
    final c = _iconQueue.putIfAbsent(package, Completer.new);
    if (!_iconsRunning) {
      _iconsRunning = true;
      unawaited(Future(_fetchIcons));
    }
    return c.future;
  }

  Future<void> _fetchIcons() async {
    while (_iconQueue.isNotEmpty) {
      final batch = [..._iconQueue.keys.take(_iconBatch)];
      final waiting = {for (final p in batch) p: _iconQueue.remove(p)!};
      await _quietly(() async {
        for (final i in await apps_api.fetchAppIcons(packages: batch)) {
          if (_isPng(i.png)) waiting.remove(i.package)?.complete(i.png);
        }
      });
      for (final c in waiting.values) {
        c.complete(null);
      }
    }
    _iconsRunning = false;
  }

  static bool _isPng(Uint8List b) => b.length >= 8 && b.length <= 128 * 1024 && b[0] == 0x89 && b[1] == 0x50 && b[2] == 0x4E && b[3] == 0x47;

  @override
  Future<AppDetails> appDetails(String packageName) async {
    _requireOnline();
    final a = _app(packageName);
    return AppDetails(
      packageName: a.package,
      label: a.label.isEmpty ? a.package : a.label,
      versionName: a.versionName.isEmpty ? null : a.versionName,
      lastUpdate: a.lastUpdateMs > 0 ? DateTime.fromMillisecondsSinceEpoch(a.lastUpdateMs, isUtc: true) : null,
    );
  }

  Future<void> _appOp(AppOperationKind kind, String? packageName, Future<void> Function() run) async {
    final id = 'app-${++_appOpCount}';
    void say(AppOperationState s, [FailureCode? f]) => _appOpsOut.add(AppOperation(id: id, packageName: packageName, kind: kind, state: s, failure: f));
    say(AppOperationState.running);
    try {
      await _call(run);
      say(AppOperationState.done);
    } on ConduitFailure catch (f) {
      say(AppOperationState.failed, f.code);
      rethrow;
    }
  }

  @override
  Future<void> launchApp(String packageName) async {
    _app(packageName);
    await _appOp(AppOperationKind.launch, packageName, () => phone_apps.openAppOnPhone(pkg: packageName));
  }

  @override
  Future<void> stopApp(String packageName) async {
    _app(packageName);
    if (packageName == companionPackageName) throw const ConduitFailure(FailureCode.permissionDenied, 'That would cut the phone off.');
    await _appOp(AppOperationKind.stop, packageName, () => phone_apps.stopApp(pkg: packageName));
  }

  @override
  Future<void> uninstallApp(String packageName) async {
    if (_app(packageName).isSystem) throw const ConduitFailure(FailureCode.permissionDenied, 'System apps cannot be uninstalled.');
    if (packageName == companionPackageName) throw const ConduitFailure(FailureCode.permissionDenied, 'Uninstall the Conduit companion on the phone itself.');
    await _appOp(AppOperationKind.uninstall, packageName, () => phone_apps.uninstallApp(pkg: packageName));
    await _quietly(_readApps);
  }

  /// Returns once it started; [appOperations] says how it ended.
  @override
  Future<void> installApk(String localPath) async {
    if (_phoneId == null) throw const ConduitFailure.notPaired();
    if (!localPath.toLowerCase().endsWith('.apk') || !File(localPath).isAbsolute) throw const ConduitFailure(FailureCode.invalidArgument, 'Choose an .apk file.');
    if (!await File(localPath).exists()) throw const ConduitFailure.notFound();
    unawaited(() async {
      try {
        await _appOp(AppOperationKind.install, null, () => phone_apps.installApk(path: localPath));
        if (_online) await _quietly(_readApps);
      } on ConduitFailure {
        // Said on the stream.
      }
    }());
  }
}
