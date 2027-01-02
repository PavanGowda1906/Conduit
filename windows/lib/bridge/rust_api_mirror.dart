part of 'rust_conduit_api.dart';

/// D11: the mirror and camera windows (scrcpy), their recordings, and mirroring without the cable.
mixin _Mirror on _Shared, _Shell {
  late final _screenRun = _Window(MirrorKind.mirror, _now, _windowsChanged);
  late final _cameraRun = _Window(MirrorKind.camera, _now, _windowsChanged);
  final _wirelessOut = _Out<WirelessScrcpyStatus>();
  final _bridgeFeed = _Feed<bridge.AdbBridgeState>();
  WirelessScrcpyStatus _wirelessNow = const WirelessScrcpyStatus(state: WirelessScrcpyState.unavailable, detailCode: 'phoneOffline');
  bridge.AdbBridgeState? _bridgeNow;
  Timer? _resumeAgain;
  bool _arming = false;
  bool _awake = false;
  int _runs = 0;
  (PhoneId, List<CameraOption>)? _cameras;

  /// The phone's name for window titles and the files of recordings.
  String get _phoneLabel;

  @override
  void _attached() {
    super._attached();
    _bridgeFeed.listen(bridge.watchAdbBridge, (s) {
      _bridgeNow = s;
      if (!_arming) _showWireless();
    });
  }

  @override
  void _wentOnline() {
    super._wentOnline();
    _resumeWireless(again: true);
  }

  @override
  void _wentOffline() {
    super._wentOffline();
    _resumeAgain?.cancel();
    unawaited(_quietly(bridge.releaseWireless));
    _setWireless(const WirelessScrcpyStatus(state: WirelessScrcpyState.unavailable, detailCode: 'phoneOffline'));
  }

  @override
  void _cleared() {
    super._cleared();
    _bridgeFeed.stop();
    _bridgeNow = null;
    _cameras = null;
    // They show the last phone.
    for (final w in [_screenRun, _cameraRun]) {
      w.stop();
    }
  }

  @override
  void _closed() {
    super._closed();
    _resumeAgain?.cancel();
    _bridgeFeed.stop();
    _wirelessOut.close();
    _screenRun.close();
    _cameraRun.close();
  }

  @override
  void _settingsChanged(AppSettings was) {
    super._settingsChanged(was);
    if (_settings.mirror.keepAwake != was.mirror.keepAwake) _windowsChanged();
  }

  /// Closes the windows and waits until their recordings are complete; lets go of the bridge.
  Future<void> _endMirrors() async {
    await _quietly(mirror_api.mirrorStopAll);
    await _quietly(bridge.releaseWireless);
  }

  /// This PC stays awake for it.
  bool get _wantsAwake => _settings.mirror.keepAwake && (_screenRun.isOpen || _cameraRun.isOpen);

  void _windowsChanged() {
    final on = _wantsAwake;
    if (on == _awake || _disposed) return;
    _awake = on;
    unawaited(_quietly(() => shell.shellKeepAwake(on_: on)));
  }

  // Mirror and camera --------------------------------------------------------------------------------------

  @override
  Future<ScrcpyStatus> scrcpyStatus() => _call(() async {
        final s = await mirror_api.scrcpyInfo();
        return ScrcpyStatus(available: s.available, version: s.available ? s.version : null, pathValid: s.available, bundledHashOk: s.genuine);
      });

  @override
  Stream<MirrorState> get mirror => _screenRun.stream;
  @override
  Future<MirrorState> mirrorSnapshot() async => _screenRun.now;
  @override
  Stream<MirrorState> get camera => _cameraRun.stream;
  @override
  Future<MirrorState> cameraSnapshot() async => _cameraRun.now;
  @override
  Future<void> stopMirror() => _screenRun.stop();
  @override
  Future<void> stopCamera() => _cameraRun.stop();

  @override
  Future<MirrorState> startMirror(MirrorRequest request) => _startWindow(_screenRun, request);

  @override
  Future<MirrorState> startCamera(MirrorRequest request) => _startWindow(_cameraRun, request);

  void _requireScrcpyPhone(PhoneId id) {
    if (_phoneId == null) throw const ConduitFailure.notPaired();
    if (id != _phoneId) throw const ConduitFailure.invalidArgument();
  }

  Future<void> _requireScrcpy() async {
    final info = await mirror_api.scrcpyInfo();
    if (!info.available || !info.genuine) throw const ConduitFailure(FailureCode.hostUnavailable, 'scrcpy is missing or damaged. Reinstall Conduit.');
  }

  /// The mirror works without the tunnel too, as long as the phone is on the cable: adb answers for that.
  Future<MirrorState> _startWindow(_Window w, MirrorRequest r) => _call(() async {
        _requireScrcpyPhone(r.phoneId);
        if (r.options.engine == MirrorEngine.native) throw const ConduitFailure.notSupported();
        if (w.isOpen) return w.now;
        await _requireScrcpy();
        if (w.isOpen || _disposed) return w.now;
        final camera = w.kind == MirrorKind.camera;
        final t = DateTime.now();
        String two(int n) => '$n'.padLeft(2, '0');
        final title = camera ? '$_phoneLabel camera' : _phoneLabel;
        return w.start(
          '${w.kind.name}-${++_runs}-${_now().microsecondsSinceEpoch}',
          r,
          _spec(
            o: r.options,
            camera: camera,
            cameraId: r.cameraId,
            cameraFace: switch (r.cameraFacing) {
              null => null,
              CameraFacing.front => mirror_api.CameraFace.front,
              CameraFacing.back => mirror_api.CameraFace.back,
              CameraFacing.external => mirror_api.CameraFace.external_,
            },
            recordAs: r.record ? '$title ${t.year}-${two(t.month)}-${two(t.day)} ${two(t.hour)}.${two(t.minute)}.${two(t.second)}' : null,
            title: title,
          ),
        );
      });

  mirror_api.MirrorSpec _spec({required String title, MirrorOptions o = const MirrorOptions(), String? app, bool camera = false, String? cameraId, mirror_api.CameraFace? cameraFace, String? recordAs}) =>
      mirror_api.MirrorSpec(
        app: app,
        camera: camera,
        cameraId: cameraId,
        cameraFace: cameraFace,
        maxSize: o.maxSize,
        bitRate: o.bitrate,
        maxFps: o.maxFps,
        rotation: switch (o.rotation) { null => null, MirrorRotation.natural => 0, MirrorRotation.rot90 => 90, MirrorRotation.rot180 => 180, MirrorRotation.rot270 => 270 },
        screenOff: !camera && (o.screenOff ?? false),
        stayAwake: !camera && (o.stayAwake ?? false),
        showTouches: !camera && (o.showTouches ?? false),
        recordAs: recordAs,
        title: title,
      );

  /// scrcpy finishes a file only when it ends: this closes the window too, for the mirror as for the camera.
  @override
  Future<String?> stopRecording(String sessionId) async {
    for (final w in [_screenRun, _cameraRun]) {
      if (w.now.sessionId == sessionId && w.now.recording) return w.finishRecording();
    }
    return null;
  }

  @override
  Future<List<CameraOption>> cameraOptions(String phoneId) => _call(() async {
        if (_phoneId == null || phoneId != _phoneId) throw const ConduitFailure.notPaired();
        if (_cameras case (final p, final list) when p == phoneId) return list;
        final found = await mirror_api.phoneCameras();
        CameraFacing facing(mirror_api.CameraFace f) => switch (f) {
              mirror_api.CameraFace.front => CameraFacing.front,
              mirror_api.CameraFace.back => CameraFacing.back,
              mirror_api.CameraFace.external_ => CameraFacing.external,
            };
        final counts = <CameraFacing, int>{};
        final list = [
          for (final c in found)
            () {
              final f = facing(c.face);
              final n = counts[f] = (counts[f] ?? 0) + 1;
              final name = switch (f) { CameraFacing.front => 'Front camera', CameraFacing.back => 'Back camera', CameraFacing.external => 'External camera' };
              return CameraOption(id: c.id, facing: f, label: n == 1 ? name : '$name $n');
            }(),
        ];
        if (phoneId == _phoneId && list.isNotEmpty) _cameras = (phoneId, list);
        return list;
      });

  // Without the cable --------------------------------------------------------------------------------------

  @override
  Stream<WirelessScrcpyStatus> get wirelessScrcpy => _wirelessOut.stream;
  @override
  Future<WirelessScrcpyStatus> wirelessScrcpyStatus() async => _wirelessNow;

  bool get _wirelessWanted => _settings.connection.wirelessScrcpyEnabled ?? true;

  void _setWireless(WirelessScrcpyStatus s) {
    if (s == _wirelessNow) return;
    _wirelessNow = s;
    _wirelessOut.add(s);
  }

  void _showWireless() {
    final b = _bridgeNow;
    _setWireless(switch (b) {
      _ when !_online => const WirelessScrcpyStatus(state: WirelessScrcpyState.unavailable, detailCode: 'phoneOffline'),
      null => const WirelessScrcpyStatus(state: WirelessScrcpyState.probing),
      _ when !b.supported => const WirelessScrcpyStatus(state: WirelessScrcpyState.unavailable, detailCode: 'phoneAppTooOld'),
      _ when b.ready => const WirelessScrcpyStatus(state: WirelessScrcpyState.ready),
      // On the cable it can't be tried; the phone knows that its port is open.
      _ when b.enabled && b.armedPort != null && _onCable => const WirelessScrcpyStatus(state: WirelessScrcpyState.ready),
      _ => const WirelessScrcpyStatus(state: WirelessScrcpyState.needsCable),
    });
  }

  bool get _onCable;

  Future<void> _readBridge() => _quietly(() async => _bridgeNow = await bridge.adbBridgeState());

  /// After each connection over the network, when the user had it on. The phone may turn its Wireless debugging on a
  /// moment later, so a miss is tried once more.
  void _resumeWireless({required bool again}) {
    unawaited(() async {
      await _readBridge();
      final b = _bridgeNow;
      if (_disposed || _arming || !_online || _onCable || !_wirelessWanted || b == null || !b.enabled || b.ready) return _showWireless();
      _setWireless(const WirelessScrcpyStatus(state: WirelessScrcpyState.probing));
      await _quietly(bridge.resumeWireless);
      await _readBridge();
      if (_disposed || _arming) return;
      _showWireless();
      if (again && _online && !(_bridgeNow?.ready ?? false)) _resumeAgain = Timer(const Duration(seconds: 10), () => _resumeWireless(again: false));
    }());
  }

  @override
  Future<void> armWirelessAdb() => _call(() async {
        _requireOnline();
        if (_arming) return;
        _arming = true;
        _resumeAgain?.cancel();
        _setWireless(const WirelessScrcpyStatus(state: WirelessScrcpyState.probing));
        try {
          await bridge.armWireless();
          await _readBridge();
          _arming = false;
          _showWireless();
        } on rust.BridgeError catch (e) {
          _arming = false;
          await _readBridge();
          if (!_online) {
            _showWireless();
          } else {
            final cable = e.kind == rust.ErrorKind.needsUsb;
            _setWireless(WirelessScrcpyStatus(state: cable ? WirelessScrcpyState.needsCable : WirelessScrcpyState.failed, detailCode: _failure(e).code.name));
          }
          rethrow;
        } finally {
          _arming = false;
        }
      });

  @override
  Future<AdbBridgeInfo> adbBridgeInfo() => _call(() async {
        if (_phoneId == null || !_online) return const AdbBridgeInfo(supported: false, running: false);
        final b = await bridge.adbBridgeState();
        return AdbBridgeInfo(supported: b.supported, running: b.ready, localPort: b.ready ? b.localPort : null);
      });

  /// The same switch as wireless mirroring: one bridge serves both. Off leaves the phone's port 5555 open for others.
  @override
  Future<void> setAdbBridgeEnabled(bool enabled) => enabled
      ? armWirelessAdb()
      : _call(() async {
          _requireOnline();
          await bridge.disarmWireless();
          await _readBridge();
          _showWireless();
        });
}

/// `null`: its window was closed.
FailureCode? _whyEnded(mirror_api.MirrorEnd? end, rust.BridgeError? error) => switch (end) {
      mirror_api.MirrorEnd.closed => null,
      mirror_api.MirrorEnd.phoneGone => FailureCode.phoneOffline,
      mirror_api.MirrorEnd.notAllowed => FailureCode.permissionDenied,
      mirror_api.MirrorEnd.cameraBusy => FailureCode.conflict,
      mirror_api.MirrorEnd.notSupported => FailureCode.unsupported,
      mirror_api.MirrorEnd.failed => FailureCode.internal,
      null => error == null ? FailureCode.internal : _failure(error).code,
    };

/// One scrcpy window: its state and its recording's clock.
class _Window {
  _Window(this.kind, this._clock, this._changed) : now = MirrorState(kind: kind, phase: MirrorPhase.idle, since: _clock());

  final MirrorKind kind;
  final DateTime Function() _clock;
  final void Function() _changed;
  final _out = _Out<MirrorState>();
  MirrorState now;
  StreamSubscription<mirror_api.MirrorEvent>? _sub;
  Completer<String?>? _ended;
  Timer? _tick;

  Stream<MirrorState> get stream => _out.stream;
  bool get isOpen => now.phase == MirrorPhase.starting || now.phase == MirrorPhase.running || now.phase == MirrorPhase.stopping;

  void _set(MirrorState s) {
    now = s;
    _out.add(s);
    _changed();
  }

  MirrorState start(String id, MirrorRequest r, mirror_api.MirrorSpec spec) {
    final ended = _ended = Completer<String?>();
    _set(MirrorState(
      sessionId: id,
      kind: kind,
      phase: MirrorPhase.starting,
      since: _clock(),
      recording: r.record,
      recordElapsed: r.record ? Duration.zero : null,
      windowTitle: spec.title,
      options: r.options,
    ));
    _sub = mirror_api.mirrorStart(id: id, spec: spec).listen(
          _onEvent,
          onError: (Object _) => _end(FailureCode.internal, null),
          // Without a last event: Rust refused to start it.
          onDone: () => ended.isCompleted ? null : _end(FailureCode.internal, null),
        );
    return now;
  }

  void _onEvent(mirror_api.MirrorEvent e) {
    if (e.shown) {
      if (now.phase != MirrorPhase.starting) return;
      _set(now.copyWith(phase: MirrorPhase.running, since: _clock()));
      if (now.recording) {
        final from = _clock();
        _tick = Timer.periodic(const Duration(seconds: 1), (_) => _set(now.copyWith(recordElapsed: _clock().difference(from))));
      }
      return;
    }
    final asked = now.phase == MirrorPhase.stopping;
    _end(asked ? null : _whyEnded(e.end, e.error), e.recording);
  }

  void _end(FailureCode? code, String? recording) {
    _tick?.cancel();
    unawaited(_sub?.cancel());
    _sub = null;
    final ended = _ended;
    if (ended != null && !ended.isCompleted) ended.complete(recording);
    _set(MirrorState(kind: kind, phase: code == null ? MirrorPhase.idle : MirrorPhase.error, since: _clock(), lastError: code));
  }

  /// Done when the window is gone.
  Future<String?> finishRecording() async {
    final ended = _ended;
    final id = now.sessionId;
    if (!isOpen || ended == null || id == null) return null;
    if (now.phase != MirrorPhase.stopping) {
      _set(now.copyWith(phase: MirrorPhase.stopping, since: _clock()));
      await _quietly(() => mirror_api.mirrorStop(id: id));
    }
    return ended.future;
  }

  Future<void> stop() async {
    await finishRecording();
  }

  void close() {
    _tick?.cancel();
    _out.close();
  }
}
