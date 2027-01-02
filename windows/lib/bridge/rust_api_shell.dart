part of 'rust_conduit_api.dart';

/// D5 and the host part of D14: pop-ups, tray, hotkeys, power, Focus, the Windows media controls and the generic toast.
mixin _Shell on _Shared, _Media {
  final _overlayOut = _Out<OverlayAction>();
  final _shellOut = _Held<ShellEvent>();
  final _powerOut = _Out<PowerState>();
  final _focusOut = _Out<FocusState>();
  final _shellFeed = _Feed<shell.ShellSignal>();

  /// Whether the native part runs. Without it there is no tray, and the window must not hide.
  bool _shellRuns = false;
  late PowerState _powerNow = PowerState(suspended: false, onBattery: false, keepAwakeHeld: false, changedAt: _now());
  FocusState _focusNow = const FocusState(mode: FocusMode.unknown);
  shell.ShellReport _shellReport = const shell.ShellReport(tray: false, chords: [], failed: []);
  bool? _startupSet;
  bool _mediaShown = false;
  Future<void> _shellQueue = Future.value();

  /// One after the other: Rust answers calls on several threads, and a pop-up must not come after its dismissal.
  Future<T> _inOrder<T>(Future<T> Function() run) {
    final done = _shellQueue.then((_) => _call(run));
    _shellQueue = done.then<void>((_) {}, onError: (Object _) {});
    return done;
  }

  Future<void> _startShell() async {
    final first = Completer<bool>();
    void answer(bool runs) => first.isCompleted ? null : first.complete(runs);
    _shellFeed.listen(shell.shellStart, (s) {
      answer(true);
      _onShell(s);
    }, onDone: () => answer(false));
    _shellRuns = await first.future.timeout(const Duration(seconds: 4), onTimeout: () => false);
  }

  Future<void> _stopShell() => _quietly(shell.shellStop);

  @override
  void _closed() {
    super._closed();
    _shellFeed.stop();
    _overlayOut.close();
    _shellOut.close();
    _powerOut.close();
    _focusOut.close();
  }

  /// Pop-ups hold what the last phone said.
  @override
  void _cleared() {
    super._cleared();
    unawaited(_quietly(dismissAllOverlays));
  }

  @override
  void _settingsChanged(AppSettings was) {
    super._settingsChanged(was);
    if (_settings.shell.mediaControls != was.shell.mediaControls) _showMedia(_nowPlayingNow());
  }

  void _filesFromExplorer(List<String> paths);

  void _onShell(shell.ShellSignal s) {
    if (_disposed) return;
    switch (s.kind) {
      case shell.ShellSignalKind.menu:
        _shellOut.add(TrayCommandEvent(s.text));
      case shell.ShellSignalKind.trayClick:
        _shellOut.add(TrayClickedEvent(switch (s.number) { 1 => TrayButton.right, 2 => TrayButton.middle, _ => TrayButton.left }));
      case shell.ShellSignalKind.hotkey:
        _shellOut.add(HotkeyEvent(s.text));
      case shell.ShellSignalKind.launch:
        _shellOut.add(SecondInstanceEvent(s.args));
      case shell.ShellSignalKind.task:
        _shellOut.add(JumpListEvent(s.text));
      case shell.ShellSignalKind.files:
        _filesFromExplorer(s.args);
      case shell.ShellSignalKind.link:
        if (Uri.tryParse(s.text) case final u?) _shellOut.add(DeepLinkEvent(u));
      case shell.ShellSignalKind.overlay:
        _overlayOut.add(OverlayAction(overlayId: s.text, actionId: s.action, timestamp: _now()));
      case shell.ShellSignalKind.power:
        final p = s.power;
        if (p == null) return;
        final woke = _powerNow.suspended && !p.suspended;
        _powerNow = PowerState(suspended: p.suspended, onBattery: p.onBattery, batteryPercent: p.percent, keepAwakeHeld: p.keptAwake, changedAt: _now());
        _powerOut.add(_powerNow);
        // The old connection is dead after sleep; waiting for that to be noticed takes long.
        if (woke && _phoneId != null) unawaited(_quietly(client.probeNow));
      case shell.ShellSignalKind.focus:
        _focusNow = FocusState(
          mode: switch (s.focus) {
            shell.FocusKind.normal => FocusMode.normal,
            shell.FocusKind.quiet => FocusMode.quietHours,
            shell.FocusKind.presentation => FocusMode.presentation,
            shell.FocusKind.fullScreen => FocusMode.fullScreenApp,
            shell.FocusKind.locked => FocusMode.locked,
            _ => FocusMode.unknown,
          },
        );
        _focusOut.add(_focusNow);
      case shell.ShellSignalKind.mediaPlay:
        _mediaKey(PlayerAction.play);
      case shell.ShellSignalKind.mediaPause:
        _mediaKey(PlayerAction.pause);
      case shell.ShellSignalKind.mediaNext:
        _mediaKey(PlayerAction.next);
      case shell.ShellSignalKind.mediaPrevious:
        _mediaKey(PlayerAction.previous);
      case shell.ShellSignalKind.mediaSeek:
        _mediaKey(PlayerAction.seek, Duration(milliseconds: s.number.toInt()));
    }
  }

  void _mediaKey(PlayerAction a, [Duration? position]) => unawaited(playerAction(a, position: position).catchError((Object _) {}));

  // D5 --------------------------------------------------------------------------------------------------

  @override
  Stream<OverlayAction> get overlayActions => _overlayOut.stream;

  shell.OverlayCard _card(OverlaySpec s) {
    final p = paletteFor(_settings.appearance);
    int rgb(ui.Color c) => c.toARGB32() & 0xFFFFFF;
    return shell.OverlayCard(
      id: s.overlayId,
      app: s.appLabel ?? '',
      title: s.title ?? '',
      body: s.body ?? '',
      actions: [
        for (final a in s.actions)
          shell.CardAction(
            id: a.id,
            label: a.label,
            kind: switch (a.kind) {
              OverlayActionKind.primary => shell.CardActionKind.primary,
              OverlayActionKind.secondary => shell.CardActionKind.secondary,
              OverlayActionKind.dismiss => shell.CardActionKind.dismiss,
            },
          ),
      ],
      timeoutMs: s.autoDismissAfter?.inMilliseconds,
      corner: switch (s.position) {
        OverlayPosition.topRight => shell.CardCorner.topRight,
        OverlayPosition.bottomRight => shell.CardCorner.bottomRight,
        OverlayPosition.topCenter => shell.CardCorner.topCenter,
      },
      colors: shell.CardColors(
        surface: rgb(p.surfaceContainerHigh),
        text: rgb(p.onSurface),
        muted: rgb(p.onSurfaceVariant),
        primary: rgb(p.primary),
        onPrimary: rgb(p.onPrimary),
        secondary: rgb(p.secondaryContainer),
        onSecondary: rgb(p.onSecondaryContainer),
        outline: rgb(p.outline),
      ),
    );
  }

  @override
  Future<void> showOverlay(OverlaySpec spec) => _inOrder(() async {
        if (!await shell.overlayShow(spec: _card(spec))) throw const ConduitFailure(FailureCode.hostUnavailable, 'The pop-up could not be shown.');
      });

  @override
  Future<void> updateOverlay(OverlaySpec spec) => _inOrder(() async {
        if (!await shell.overlayUpdate(spec: _card(spec))) throw const ConduitFailure.notFound();
      });

  @override
  Future<void> dismissOverlay(String overlayId) => _inOrder(() => shell.overlayDismiss(id: overlayId));

  @override
  Future<void> dismissAllOverlays() => _inOrder(shell.overlayDismiss);

  // D14 -------------------------------------------------------------------------------------------------

  @override
  Stream<ShellEvent> get shellEvents => _shellOut.stream;
  @override
  Stream<PowerState> get power => _powerOut.stream;
  @override
  Future<PowerState> powerSnapshot() async => _powerNow;
  @override
  Stream<FocusState> get focus => _focusOut.stream;
  @override
  Future<FocusState> focusSnapshot() async => _focusNow;

  @override
  Future<void> configureShell(ShellConfig config) => _inOrder(() async {
        if (_disposed) return;
        _shellReport = await shell.shellConfigure(
          hotkeys: [for (final h in config.hotkeys) if (h.enabled && h.chord.isNotEmpty) shell.ShellHotkey(action: h.actionId, chord: h.chord)],
          menu: [for (final m in config.trayMenu) shell.ShellMenuItem(id: m.id, label: m.label, enabled: m.enabled)],
          connected: config.overlayIconState == OverlayIconState.connected,
          tooltip: config.systrayTooltip ?? 'Conduit',
          badge: !_settings.shell.taskbarBadge
              ? shell.TaskbarBadge.none
              : switch (config.overlayIconState) {
                  OverlayIconState.none => shell.TaskbarBadge.none,
                  OverlayIconState.connected => shell.TaskbarBadge.connected,
                  OverlayIconState.searching => shell.TaskbarBadge.searching,
                  OverlayIconState.problem => shell.TaskbarBadge.problem,
                },
          tasks: [if (_settings.shell.jumpList) for (final t in config.jumpListTasks) shell.ShellMenuItem(id: t.id, label: t.label, enabled: true)],
        );
        if (_startupSet == config.startOnLogin) return;
        if (await shell.setStartup(on_: config.startOnLogin)) _startupSet = config.startOnLogin;
      });

  @override
  Future<ShellInfo> shellInfo() => _inOrder(() async => ShellInfo(
        trayAvailable: _shellReport.tray,
        registeredChords: _shellReport.chords,
        failedHotkeys: _shellReport.failed,
        startupEnabled: await shell.startupEnabled(),
        // The runner sees to it.
        singleInstance: true,
        overlayHostAvailable: _shellRuns,
      ));

  @override
  Future<void> requestGenericSystemToast(GenericToastKind kind) => _inOrder(() async {
        final shown = await shell.shellToast(
          kind: switch (kind) {
            GenericToastKind.phoneAlert => shell.ToastKind.phoneAlert,
            GenericToastKind.call => shell.ToastKind.call,
            GenericToastKind.transferDone => shell.ToastKind.transferDone,
          },
        );
        if (!shown) throw const ConduitFailure(FailureCode.hostUnavailable, 'Windows did not show the notification.');
      });

  /// Windows' media controls follow the phone, when the user wants that.
  @override
  void _showMedia(NowPlaying n) {
    final m = _shellRuns && _settings.shell.mediaControls ? n.metadata : null;
    if (m == null && !_mediaShown) return;
    _mediaShown = m != null;
    unawaited(_quietly(() => _inOrder(() => shell.shellNowPlaying(
          media: m == null
              ? null
              : shell.ShellNowPlaying(
                  title: m.title ?? '',
                  artist: m.artist ?? '',
                  album: m.album ?? '',
                  artwork: m.artwork,
                  playing: m.isPlaying ?? false,
                  canNext: m.canNext ?? false,
                  canPrevious: m.canPrev ?? false,
                  canSeek: m.canSeek ?? false,
                  positionMs: m.position?.inMilliseconds,
                  durationMs: m.duration?.inMilliseconds,
                ),
        ))));
  }
}
