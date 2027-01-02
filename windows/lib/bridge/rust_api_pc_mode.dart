part of 'rust_conduit_api.dart';

/// D12: PC Mode, apps in windows, the phone's levels.
///
/// An app opens on PC Mode's desktop while that runs, else in a window of its own.
mixin _PcMode on _Mirror {
  static const _idle = PcModeState(active: false, phase: MirrorPhase.idle);

  final _pcOut = _Out<PcModeState>();
  final _windowsOut = _Out<List<AppWindowInfo>>();
  final _levelsOut = _Out<DeviceLevels>();
  PcModeState _pcNow = _idle;
  StreamSubscription<pc_api.PcModeEvent>? _pcSub;
  Completer<void>? _pcEnded;
  bool _pcAwake = false;

  /// On PC Mode's desktop.
  List<AppWindowInfo> _onDesktop = const [];

  /// In windows of their own, by session id.
  final _apps = <String, (_Window, String package)>{};
  String? _front;
  Timer? _frontTimer;
  List<AppWindowInfo> _windowsNow = const [];
  DeviceLevels _levelsNow = _noLevels;
  static const _noLevels = DeviceLevels(levelsAvailable: false, volumeAvailable: false, brightnessAvailable: false);

  /// The app's name as the phone gives it.
  String _appName(String package);

  @override
  void _wentOnline() {
    super._wentOnline();
    // What an earlier run could not put back. Later than the bridge, which may be the only way to the phone.
    unawaited(Future<void>.delayed(const Duration(seconds: 5), () async {
      if (_disposed || !_online || _pcNow.active) return;
      await _quietly(pc_api.restorePhoneSettings);
    }));
  }

  @override
  void _wentOffline() {
    super._wentOffline();
    _setLevels(_noLevels);
  }

  @override
  void _cleared() {
    super._cleared();
    unawaited(_quietly(stopPcMode));
    for (final a in _apps.values.toList()) {
      unawaited(a.$1.stop());
    }
  }

  @override
  void _closed() {
    super._closed();
    _frontTimer?.cancel();
    unawaited(_pcSub?.cancel());
    _pcOut.close();
    _windowsOut.close();
    _levelsOut.close();
    for (final a in _apps.values) {
      a.$1.close();
    }
  }

  @override
  Future<void> _endMirrors() async {
    await _quietly(stopPcMode);
    await _quietly(pc_api.restorePhoneSettings);
    await super._endMirrors();
  }

  @override
  bool get _wantsAwake => super._wantsAwake || (_pcAwake && _pcNow.phase == MirrorPhase.running) || (_settings.mirror.keepAwake && _apps.isNotEmpty);

  // PC Mode --------------------------------------------------------------------------------------------------

  @override
  Stream<PcModeState> get pcMode => _pcOut.stream;
  @override
  Future<PcModeState> pcModeSnapshot() async => _pcNow;

  void _setPc(PcModeState s) {
    if (s == _pcNow) return;
    _pcNow = s;
    _pcOut.add(s);
    _windowsChanged();
  }

  @override
  Future<PcModeState> startPcMode(PcModeRequest r) => _call(() async {
        _requireScrcpyPhone(r.phoneId);
        if (_pcNow.active) return _pcNow;
        await _requireScrcpy();
        if (_pcNow.active || _disposed) return _pcNow;
        final id = 'pc-${++_runs}-${_now().microsecondsSinceEpoch}';
        final monitor = r.monitorIndex ?? 0;
        final ended = _pcEnded = Completer<void>();
        _pcAwake = r.keepAwake;
        _setPc(PcModeState(active: true, sessionId: id, monitorIndex: monitor, phase: MirrorPhase.starting));
        final custom = !r.matchMonitorResolution;
        _pcSub = pc_api
            .pcModeStart(
              id: id,
              spec: pc_api.PcModeSpec(
                monitor: monitor < 0 ? 0 : monitor,
                width: custom ? r.customWidth : null,
                height: custom ? r.customHeight : null,
                dpi: custom ? r.dpi : null,
                title: 'PC Mode - $_phoneLabel',
              ),
            )
            .listen(
              _onPcEvent,
              onError: (Object _) => _pcEnd(FailureCode.internal),
              onDone: () => ended.isCompleted ? null : _pcEnd(FailureCode.internal),
            );
        return _pcNow;
      });

  PcModeState _pcWith({int? display, MirrorPhase? phase, int? windows}) => PcModeState(
        active: true,
        sessionId: _pcNow.sessionId,
        virtualDisplayId: display ?? _pcNow.virtualDisplayId,
        monitorIndex: _pcNow.monitorIndex,
        phase: phase ?? _pcNow.phase,
        windowCount: windows ?? _pcNow.windowCount,
      );

  void _onPcEvent(pc_api.PcModeEvent e) {
    if (e.display case final d?) {
      if (_pcNow.phase == MirrorPhase.starting) _setPc(_pcWith(display: d, phase: MirrorPhase.running));
    } else if (e.windows case final w?) {
      _onDesktop = [
        for (final x in w)
          AppWindowInfo(
            windowId: 'task-${x.id}',
            packageName: x.package,
            title: _appName(x.package),
            displayId: _pcNow.virtualDisplayId,
            bounds: WindowBounds(x: x.left, y: x.top, w: x.width, h: x.height),
            isFocused: x.inFront,
          ),
      ];
      _setPc(_pcWith(windows: w.length));
      _showWindows();
    } else {
      final asked = _pcNow.phase == MirrorPhase.stopping;
      _pcEnd(asked ? null : _whyEnded(e.end, e.error));
    }
  }

  void _pcEnd(FailureCode? code) {
    unawaited(_pcSub?.cancel());
    _pcSub = null;
    _pcAwake = false;
    _onDesktop = const [];
    _setPc(code == null ? _idle : PcModeState(active: false, phase: MirrorPhase.error, lastError: code));
    _showWindows();
    final ended = _pcEnded;
    if (ended != null && !ended.isCompleted) ended.complete();
  }

  /// Done when the phone has its own settings back.
  @override
  Future<void> stopPcMode() async {
    final (id, ended) = (_pcNow.sessionId, _pcEnded);
    if (!_pcNow.active || id == null || ended == null) return;
    if (_pcNow.phase != MirrorPhase.stopping) {
      _setPc(_pcWith(phase: MirrorPhase.stopping));
      await _quietly(() => pc_api.pcModeStop(id: id));
    }
    await ended.future;
  }

  // App windows ----------------------------------------------------------------------------------------------

  @override
  Stream<List<AppWindowInfo>> get appWindows => _windowsOut.stream;
  @override
  Future<List<AppWindowInfo>> appWindowsSnapshot() async => _windowsNow;

  void _showWindows() {
    final now = List<AppWindowInfo>.unmodifiable([
      ..._onDesktop,
      for (final MapEntry(key: id, value: (_, package)) in _apps.entries) AppWindowInfo(windowId: id, packageName: package, title: _appName(package), isFocused: id == _front),
    ]);
    if (listEquals(now, _windowsNow)) return;
    _windowsNow = now;
    _windowsOut.add(now);
  }

  @override
  Future<void> openAppWindow(String packageName) => _call(() async {
        if (!isValidPackageName(packageName)) throw const ConduitFailure.invalidArgument();
        final phone = _phoneId;
        if (phone == null) throw const ConduitFailure.notPaired();
        if (_pcNow.phase == MirrorPhase.running) return pc_api.pcModeOpen(package: packageName);
        for (final MapEntry(key: id, value: (_, package)) in _apps.entries) {
          if (package == packageName) return mirror_api.mirrorFocus(id: id);
        }
        await _requireScrcpy();
        if (_disposed || _phoneId != phone) return;
        final id = 'app-${++_runs}-${_now().microsecondsSinceEpoch}';
        late final _Window w;
        w = _Window(MirrorKind.appWindow, _now, () {
          if (!w.isOpen && _apps.remove(id) != null) {
            w.close();
            if (_apps.isEmpty) _frontTimer?.cancel();
          }
          _showWindows();
          _windowsChanged();
        });
        _apps[id] = (w, packageName);
        w.start(id, MirrorRequest(phoneId: phone), _spec(title: _appName(packageName), app: packageName));
        _frontTimer?.cancel();
        _frontTimer = Timer.periodic(const Duration(seconds: 1), (_) => unawaited(_lookWhoIsInFront()));
        _showWindows();
      });

  Future<void> _lookWhoIsInFront() => _quietly(() async {
        final open = await mirror_api.mirrorWindows();
        _front = open.where((w) => w.inFront).firstOrNull?.id;
        if (!_disposed) _showWindows();
      });

  int? _task(String windowId) => windowId.startsWith('task-') ? int.tryParse(windowId.substring(5)) : null;

  @override
  Future<void> closeAppWindow(String windowId) => _call(() async {
        if (_task(windowId) case final t?) return pc_api.pcModeClose(windowId: t);
        await _apps[windowId]?.$1.stop();
      });

  @override
  Future<void> focusAppWindow(String windowId) => _call(() async {
        if (_task(windowId) case final t?) return pc_api.pcModeFocus(windowId: t);
        if (!_apps.containsKey(windowId)) throw const ConduitFailure.notFound();
        await mirror_api.mirrorFocus(id: windowId);
        await _lookWhoIsInFront();
      });

  // Levels ---------------------------------------------------------------------------------------------------

  @override
  Stream<DeviceLevels> get deviceLevels => _levelsOut.stream;

  void _setLevels(DeviceLevels l) {
    if (l == _levelsNow) return;
    _levelsNow = l;
    _levelsOut.add(l);
  }

  void _gotLevels(pc_api.PhoneLevels l) => _setLevels(DeviceLevels(
        mediaVolume: l.volume,
        mediaVolumeMax: l.volume == null ? null : 100,
        brightness: l.brightness,
        levelsAvailable: l.volume != null || l.brightness != null,
        volumeAvailable: l.volume != null,
        brightnessAvailable: l.brightness != null,
      ));

  /// Read from the phone each time. Without adb there are none, which is no failure.
  @override
  Future<DeviceLevels> deviceLevelsSnapshot() async {
    if (_phoneId == null) return _noLevels;
    try {
      _gotLevels(await pc_api.phoneLevels());
    } on rust.BridgeError {
      _setLevels(_noLevels);
    }
    return _levelsNow;
  }

  Future<void> _setLevel(int level, Future<pc_api.PhoneLevels> Function() send) => _call(() async {
        if (level < 0 || level > 100) throw const ConduitFailure.invalidArgument();
        if (_phoneId == null) throw const ConduitFailure.notPaired();
        _gotLevels(await send());
      });

  @override
  Future<void> setMediaVolume(int level) => _setLevel(level, () => pc_api.setPhoneVolume(percent: level));
  @override
  Future<void> setBrightness(int level) => _setLevel(level, () => pc_api.setPhoneBrightness(percent: level));
}
