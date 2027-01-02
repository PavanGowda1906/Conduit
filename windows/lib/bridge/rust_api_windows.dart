part of 'rust_conduit_api.dart';

/// D15, as far as it is built: the Windows Hello lock, "Send to" in Explorer, the jump list and the taskbar badge.
mixin _Windows on _Shell, _Files {
  /// A "yes" from Windows Hello is good for the one action it was asked for, soon after.
  static const _helloWindow = Duration(seconds: 60);

  final _shellFilesOut = _Held<IncomingShellFiles>();
  final Map<String, IncomingShellFiles> _shellFiles = {};
  int _shellFilesCount = 0;
  DateTime? _helloAt;

  @override
  void _closed() {
    super._closed();
    _shellFilesOut.close();
  }

  /// What this start was asked for ("Send to" or a task of the jump list while Conduit was not running).
  void _launchedWith(List<String> args) {
    if (args.isEmpty) return;
    platform.launchSignals(args: args).forEach(_onShell);
  }

  // Hello ------------------------------------------------------------------------------------------------

  @override
  Future<VaultStatus> vaultStatus() => _call(() async => VaultStatus(
        helloAvailable: await platform.helloState() == platform.HelloState.ready,
        lockEnabled: _settings.advanced.vaultLockEnabled,
        locked: _settings.advanced.vaultLockEnabled,
        lastVerifiedAt: _helloAt,
      ));

  @override
  Future<bool> verifyHello(String reason) => _call(() async {
        _helloAt = null;
        final yes = await platform.helloAsk(why: reason);
        if (yes == null) throw const ConduitFailure(FailureCode.hostUnavailable, 'Windows Hello is not available now.');
        if (yes) _helloAt = _now();
        return yes;
      });

  /// Uses up the last "yes", or asks. Throws when it was not them.
  Future<void> _requireHello(String reason) async {
    final at = _helloAt;
    final fresh = at != null && _now().difference(at) < _helloWindow;
    if (!fresh && !await verifyHello(reason)) throw const ConduitFailure(FailureCode.cancelled, 'Windows Hello did not confirm.');
    _helloAt = null;
  }

  /// For what the lock guards.
  Future<void> _helloGuard(String reason) async {
    if (_settings.advanced.vaultLockEnabled) await _requireHello(reason);
  }

  @override
  Future<void> setVaultLockEnabled(bool enabled) => _call(() async {
        if (enabled == _settings.advanced.vaultLockEnabled) return;
        // Who took their PIN away had to confirm that to Windows; the lock could not be opened any more.
        final gone = !enabled && await platform.helloState() == platform.HelloState.notSetUp;
        if (!gone) await _requireHello(enabled ? 'Turn on the Windows Hello lock' : 'Turn off the Windows Hello lock');
        await _saveSettings(_settings.apply(SettingsPatch(advanced: AdvancedSettingsPatch(vaultLockEnabled: enabled))));
      });

  Future<AppSettings> _saveSettings(AppSettings next);

  // Explorer and the taskbar -------------------------------------------------------------------------------

  @override
  Future<List<ShellIntegrationStatus>> shellIntegrations() => _call(() async => [
        ShellIntegrationStatus(kind: ShellIntegrationKind.sendToPhone, available: _shellRuns, enabled: await platform.sendToEnabled()),
        const ShellIntegrationStatus(kind: ShellIntegrationKind.shareTarget, available: false, enabled: false, detail: 'needsMsix'),
        ShellIntegrationStatus(kind: ShellIntegrationKind.jumpList, available: _shellRuns, enabled: _settings.shell.jumpList),
        ShellIntegrationStatus(kind: ShellIntegrationKind.overlayIcon, available: _shellRuns, enabled: _settings.shell.taskbarBadge),
      ]);

  @override
  Future<ShellIntegrationStatus> shellIntegrationStatus() async => (await shellIntegrations()).first;

  @override
  Future<void> setShellIntegrationEnabled(ShellIntegrationKind kind, bool enabled) => _call(() async {
        switch (kind) {
          case ShellIntegrationKind.sendToPhone:
            if (!await platform.setSendTo(on_: enabled)) throw const ConduitFailure(FailureCode.hostUnavailable, 'Windows did not change the Send to menu.');
          case ShellIntegrationKind.jumpList:
            await _saveSettings(_settings.apply(SettingsPatch(shell: ShellSettingsPatch(jumpList: enabled))));
          case ShellIntegrationKind.overlayIcon:
            await _saveSettings(_settings.apply(SettingsPatch(shell: ShellSettingsPatch(taskbarBadge: enabled))));
          case ShellIntegrationKind.shareTarget:
            throw const ConduitFailure.notSupported();
        }
      });

  @override
  Stream<IncomingShellFiles> get incomingShellFiles => _shellFilesOut.stream;

  @override
  void _filesFromExplorer(List<String> paths) {
    if (paths.isEmpty) return;
    final f = IncomingShellFiles(id: 'explorer-${++_shellFilesCount}', paths: paths, receivedAt: _now());
    _shellFiles[f.id] = f;
    // Cards nobody answered.
    while (_shellFiles.length > 20) {
      _shellFiles.remove(_shellFiles.keys.first);
    }
    _shellFilesOut.add(f);
  }

  /// All or nothing: every file is looked at before the first is sent.
  @override
  Future<void> respondToIncomingShellFiles(String id, bool accept) => _call(() async {
        final f = _shellFiles[id];
        if (f == null) throw const ConduitFailure.notFound();
        if (accept) {
          _requireOnline();
          for (final p in f.paths) {
            if (await FileSystemEntity.isDirectory(p)) throw const ConduitFailure(FailureCode.invalidArgument, 'Folders cannot be sent, only files.');
            if (!await FileSystemEntity.isFile(p)) throw const ConduitFailure.notFound();
          }
          for (final p in f.paths) {
            await enqueueUpload(p, _settings.files.incomingFolder);
          }
        }
        _shellFiles.remove(id);
      });
}
