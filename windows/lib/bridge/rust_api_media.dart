part of 'rust_conduit_api.dart';

/// D7: battery, storage and what the phone plays. The phone sends no network, signal or Wi-Fi name: those stay null.
mixin _Media on _Shared, _Alerts {
  final _telemetryOut = _Out<Telemetry>();
  final _nowPlayingOut = _Out<NowPlaying>();
  final _telemetryFeed = _Feed<device.TelemetryEvent>();
  late final _telemetryPace = _Pace(_publishTelemetry);
  late final _mediaPace = _Pace(_publishMedia);

  device.Battery? _battery;
  files.Storage? _storage;
  late Telemetry _telemetryNow = Telemetry(updatedAt: _now(), sequence: 0);

  device.Media? _media;
  device.Player? _player;
  DateTime? _playerAt;
  Uint8List? _artwork;
  int _mediaSequence = 0;

  @override
  Stream<Telemetry> get telemetry => _telemetryOut.stream;
  @override
  Future<Telemetry> telemetrySnapshot() async => _telemetryNow;
  @override
  Stream<NowPlaying> get nowPlaying => _nowPlayingOut.stream;
  @override
  Future<NowPlaying> nowPlayingSnapshot() async => _nowPlayingNow();

  @override
  void _attached() {
    super._attached();
    _telemetryFeed.listen(device.watchTelemetry, _onTelemetry);
  }

  @override
  void _wentOnline() {
    super._wentOnline();
    unawaited(_readStorage());
  }

  @override
  void _wentOffline() {
    super._wentOffline();
    if (_media == null && _player == null) return;
    _media = null;
    _player = null;
    _artwork = null;
    _mediaPace();
  }

  @override
  void _cleared() {
    super._cleared();
    _telemetryFeed.stop();
    _battery = null;
    _storage = null;
    _media = null;
    _player = null;
    _artwork = null;
    _telemetryPace();
    _mediaPace();
  }

  @override
  void _closed() {
    super._closed();
    _telemetryFeed.stop();
    _telemetryPace.stop();
    _mediaPace.stop();
    _telemetryOut.close();
    _nowPlayingOut.close();
  }

  void _onTelemetry(device.TelemetryEvent e) {
    if (_disposed) return;
    final snap = e.snapshot;
    final battery = snap?.battery ?? e.battery;
    final media = snap?.media ?? e.media;
    final call = snap?.call ?? e.call;
    if (battery != null) {
      _battery = battery;
      _telemetryPace();
    }
    if (media != null) {
      final was = _media;
      final same = was != null && (was.package, was.title, was.artist, was.album) == (media.package, media.title, media.artist, media.album);
      // The picture comes once per track.
      _artwork = media.artworkJpeg ?? (same ? _artwork : null);
      _media = media;
      _mediaPace();
    }
    if (e.player case final p?) {
      _player = p;
      _playerAt = _now();
      _mediaPace();
    }
    if (call != null) _onCall(call);
  }

  /// Best effort: it needs All Files Access on the phone.
  Future<void> _readStorage() => _quietly(() async {
        final s = await files.storageSummary();
        if (_disposed || !_online) return;
        _storage = s;
        _telemetryPace();
      });

  void _publishTelemetry() {
    if (_disposed) return;
    _telemetryNow = Telemetry(
      batteryPercent: _battery?.levelPct.clamp(0, 100),
      charging: _battery?.isCharging,
      storageFreeBytes: _storage?.freeBytes.toInt(),
      storageTotalBytes: _storage?.totalBytes.toInt(),
      updatedAt: _now(),
      sequence: _nextSequence(),
    );
    _telemetryOut.add(_telemetryNow);
  }

  void _publishMedia() {
    if (_disposed) return;
    _mediaSequence = _nextSequence();
    final now = _nowPlayingNow();
    _nowPlayingOut.add(now);
    _showMedia(now);
  }

  /// The Windows media controls ([_Shell]).
  void _showMedia(NowPlaying n);

  /// The player's line, when it is about the app that plays.
  device.Player? get _ownPlayer {
    final p = _player;
    return p != null && p.available && p.package == _media?.package ? p : null;
  }

  /// The position is worked out for this moment, so a later listener does not start from an old one.
  NowPlaying _nowPlayingNow() {
    final m = _media;
    if (m == null || !m.available) return NowPlaying(updatedAt: _now(), sequence: _mediaSequence);
    final p = _ownPlayer;
    Duration? position;
    final duration = p == null || p.durationMs <= 0 ? null : Duration(milliseconds: p.durationMs);
    if (p != null && p.positionMs >= 0) {
      position = Duration(milliseconds: p.positionMs) + (p.isAdvancing ? _now().difference(_playerAt ?? _now()) : Duration.zero);
      if (duration != null && position > duration) position = duration;
    }
    return NowPlaying(
      metadata: MediaMetadata(
        title: _Alerts._filled(m.title),
        artist: _Alerts._filled(m.artist),
        album: _Alerts._filled(m.album),
        artwork: _artwork,
        duration: duration,
        position: position,
        isPlaying: m.isPlaying,
        canSeek: p?.canSeek ?? false,
        canNext: m.canNext,
        canPrev: m.canPrev,
      ),
      updatedAt: _now(),
      sequence: _mediaSequence,
    );
  }

  @override
  Future<void> playerAction(PlayerAction action, {Duration? position}) => _call(() async {
        _requireOnline();
        final m = _media;
        if (m == null || !m.available) throw const ConduitFailure(FailureCode.conflict, 'Nothing is playing.');
        if (action == PlayerAction.seek) {
          final p = _ownPlayer;
          if (p == null || !p.canSeek) throw const ConduitFailure.notSupported();
          if (position == null || position.isNegative) throw const ConduitFailure.invalidArgument();
          return device.playerSeek(package: p.package, positionMs: position.inMilliseconds);
        }
        if (action == PlayerAction.next && !m.canNext || action == PlayerAction.previous && !m.canPrev) throw const ConduitFailure.notSupported();
        await device.mediaControl(
          command: switch (action) {
            PlayerAction.play => device.MediaCommand.play,
            PlayerAction.pause => device.MediaCommand.pause,
            PlayerAction.next => device.MediaCommand.next,
            _ => device.MediaCommand.prev,
          },
        );
      });
}
