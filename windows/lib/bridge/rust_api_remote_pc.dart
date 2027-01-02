part of 'rust_conduit_api.dart';

/// D12: Remote PC. Calling [startRemotePc] is the user's yes on this PC, for one session.
mixin _RemotePc on _PcMode {
  /// On this PC's screen for as long as the phone may control it, also while Conduit's window is hidden.
  static const _sign = 'remote-pc';

  final _remoteOut = _Out<RemotePcState>();
  final _remoteFeed = _Feed<remote.RemotePcNews>();
  StreamSubscription<OverlayAction>? _signClicks;
  RemotePcState _remoteNow = const RemotePcState(active: false, phase: MirrorPhase.idle);
  int _monitors = 1;
  DateTime? _allowedAt;

  @override
  void _attached() {
    super._attached();
    _signClicks ??= overlayActions.listen((a) {
      if (a.overlayId == _sign) unawaited(_quietly(stopRemotePc));
    });
    _remoteFeed.listen(remote.watchRemotePc, _onRemote);
  }

  @override
  void _wentOffline() {
    super._wentOffline();
    unawaited(_quietly(stopRemotePc));
  }

  @override
  void _cleared() {
    super._cleared();
    _remoteFeed.stop();
    _setRemote(MirrorPhase.idle);
  }

  @override
  void _closed() {
    super._closed();
    _remoteFeed.stop();
    unawaited(_signClicks?.cancel());
    _remoteOut.close();
  }

  @override
  Future<void> _endMirrors() async {
    await _quietly(stopRemotePc);
    await super._endMirrors();
  }

  @override
  Stream<RemotePcState> get remotePc => _remoteOut.stream;

  Future<void> _countMonitors() => _quietly(() async => _monitors = await pc_api.monitorCount());

  @override
  Future<RemotePcState> remotePcSnapshot() async {
    await _countMonitors();
    _setRemote(_remoteNow.phase, monitor: _remoteNow.selectedMonitor);
    return _remoteNow;
  }

  void _setRemote(MirrorPhase phase, {int? monitor}) {
    final live = phase == MirrorPhase.running;
    if (phase == MirrorPhase.idle) _allowedAt = null;
    final now = RemotePcState(
      active: live,
      phase: phase,
      consentedAt: live ? _allowedAt : null,
      monitorCount: _monitors,
      selectedMonitor: phase == MirrorPhase.idle ? null : monitor,
      capturingInput: live,
    );
    if (now == _remoteNow) return;
    final was = _remoteNow.active;
    _remoteNow = now;
    _remoteOut.add(now);
    if (live && !was) {
      // Nobody controls a PC that does not say so.
      unawaited(showOverlay(_onSign).catchError((Object _) => stopRemotePc()));
    } else if (was && !live) {
      unawaited(_quietly(() => dismissOverlay(_sign)));
    }
  }

  static const _onSign = OverlaySpec(
    overlayId: _sign,
    kind: OverlayKind.alert,
    variant: OverlayVariant.toast,
    title: 'Remote PC is on',
    body: 'Your phone sees this screen and can control this PC.',
    position: OverlayPosition.topCenter,
    actions: [OverlayActionSpec(id: 'stop', label: 'Stop', kind: OverlayActionKind.primary)],
  );

  /// `starting` without a yes is the phone's question; the page shows the consent card for it.
  void _onRemote(remote.RemotePcNews n) {
    switch (n) {
      case remote.RemotePcNews.asks:
        if (_allowedAt == null) _setRemote(MirrorPhase.starting);
      case remote.RemotePcNews.askOver:
        if (_allowedAt == null) _setRemote(MirrorPhase.idle);
      case remote.RemotePcNews.live:
        if (_allowedAt != null) _setRemote(MirrorPhase.running, monitor: _remoteNow.selectedMonitor);
      case remote.RemotePcNews.ended:
        _setRemote(MirrorPhase.idle);
    }
  }

  @override
  Future<void> startRemotePc(RemotePcRequest r) => _call(() async {
        // The question cannot be skipped, and the phone's app takes no sound of this PC.
        if (!r.requireConsent) throw const ConduitFailure(FailureCode.invalidArgument, 'Remote PC always asks for consent.');
        if (r.audio) throw const ConduitFailure.notSupported();
        _requireOnline();
        if (r.phoneId != null && r.phoneId != _phoneId) throw const ConduitFailure.invalidArgument();
        await _countMonitors();
        final monitor = r.monitorIndex ?? 0;
        if (monitor < 0 || monitor >= _monitors) throw const ConduitFailure.invalidArgument();
        if (_allowedAt != null) return;
        if (!_shellRuns) throw const ConduitFailure(FailureCode.hostUnavailable, 'Conduit cannot show on this screen that Remote PC is on.');
        _allowedAt = _now();
        _setRemote(MirrorPhase.starting, monitor: monitor);
        try {
          final open = await remote.allowRemotePc(monitor: monitor);
          if (open && _allowedAt != null) _setRemote(MirrorPhase.running, monitor: monitor);
        } catch (_) {
          _setRemote(MirrorPhase.idle);
          rethrow;
        }
      });

  @override
  Future<void> stopRemotePc() async {
    await _quietly(remote.endRemotePc);
    _setRemote(MirrorPhase.idle);
  }
}
