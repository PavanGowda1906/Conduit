part of 'rust_conduit_api.dart';

/// D4: alerts and calls. Content stays in memory and goes with the phone it came from.
mixin _Alerts on _Shared {
  /// A change between cable and Wi-Fi takes a moment: the list does not turn stale before this.
  static const _staleGrace = Duration(seconds: 5);
  static const _testPrefix = 'conduit.test.';

  final _alertsOut = _Out<AlertSnapshot>();
  final _callOut = _Out<CallState>();
  final _notifFeed = _Feed<notifications.NotifEvent>();
  final Map<String, notifications.Notif> _notifs = {};
  Timer? _staleTimer;
  bool _stale = false;
  bool _listenerBound = true;
  int _testCount = 0;
  late AlertSnapshot _alerts = const AlertSnapshot(sequence: 0, listenerHealthy: true);
  late CallState _callState = CallState(phase: CallPhase.idle, since: _now(), sequence: 0);

  @override
  Stream<AlertSnapshot> get alerts => _alertsOut.stream;
  @override
  Future<AlertSnapshot> alertSnapshot() async => _alerts;
  @override
  Stream<CallState> get call => _callOut.stream;
  @override
  Future<CallState> callSnapshot() async => _callState;

  @override
  void _attached() {
    super._attached();
    _notifFeed.listen(notifications.watchNotifications, _onNotif);
  }

  @override
  void _cleared() {
    super._cleared();
    _notifFeed.stop();
    _staleTimer?.cancel();
    _staleTimer = null;
    _notifs.clear();
    _stale = false;
    _listenerBound = true;
    _publishAlerts();
    _setCall(CallPhase.idle);
  }

  @override
  void _wentOffline() {
    super._wentOffline();
    // Nobody knows whether it still rings.
    _setCall(CallPhase.idle);
  }

  @override
  void _settingsChanged(AppSettings was) {
    super._settingsChanged(was);
    if (was.connection.notificationRules != _settings.connection.notificationRules) _publishAlerts();
  }

  @override
  void _closed() {
    super._closed();
    _notifFeed.stop();
    _staleTimer?.cancel();
    _notifs.clear();
    _alertsOut.close();
    _callOut.close();
  }

  void _onNotif(notifications.NotifEvent e) {
    if (_disposed) return;
    switch (e.kind) {
      case notifications.NotifEventKind.toast || notifications.NotifEventKind.changed:
        if (e.item case final n?) _notifs[n.key] = n;
      case notifications.NotifEventKind.removed:
        _notifs.remove(e.key);
      case notifications.NotifEventKind.synced:
        _listenerBound = e.listenerBound;
        if (e.listenerBound) {
          _notifs
            ..removeWhere((k, _) => !k.startsWith(_testPrefix))
            ..addEntries(e.items.map((n) => MapEntry(n.key, n)));
          _fresh();
        } else {
          _growStale();
        }
      case notifications.NotifEventKind.listenerChanged:
        _listenerBound = e.listenerBound;
        if (!e.listenerBound) _growStale();
      case notifications.NotifEventKind.stale:
        _growStale();
    }
    _publishAlerts();
  }

  void _fresh() {
    _staleTimer?.cancel();
    _staleTimer = null;
    _stale = false;
  }

  void _growStale() {
    if (_stale || _staleTimer != null) return;
    _staleTimer = Timer(_staleGrace, () {
      _staleTimer = null;
      _stale = true;
      _publishAlerts();
    });
  }

  void _publishAlerts() {
    if (_disposed) return;
    final rules = _settings.connection.notificationRules;
    final items = [
      for (final n in _notifs.values)
        if (rules[n.package] != AlertRule.hide) _alertItem(n),
    ]..sort((a, b) => a.when != b.when ? b.when.compareTo(a.when) : a.id.compareTo(b.id));
    _alerts = AlertSnapshot(items: List.unmodifiable(items), sequence: _nextSequence(), listenerHealthy: _listenerBound);
    _alertsOut.add(_alerts);
  }

  static String? _filled(String s) => s.isEmpty ? null : s;

  /// Rust already took title, text and code out of redacted ones.
  AlertItem _alertItem(notifications.Notif n) => AlertItem(
        id: n.key,
        phoneId: _phoneId ?? '',
        packageName: n.package,
        appLabel: _filled(n.appLabel),
        title: _filled(n.title),
        body: _filled(n.text),
        when: DateTime.fromMillisecondsSinceEpoch(n.postTimeMs, isUtc: true),
        isOngoing: n.isOngoing,
        isSilent: n.isSilent,
        isSensitive: n.isSensitive || n.redacted,
        isStale: _stale,
        otp: n.otp,
        kind: switch (n) {
          _ when n.isCall => AlertKind.call,
          _ when n.package == companionPackageName => AlertKind.system,
          _ when n.isSilent => AlertKind.silent,
          _ => AlertKind.message,
        },
      );

  @override
  Future<void> dismissAlert(String id) => _call(() async {
        if (!_notifs.containsKey(id)) return;
        if (!id.startsWith(_testPrefix)) await notifications.dismissNotification(key: id);
        if (_notifs.remove(id) != null) _publishAlerts();
      });

  @override
  Future<void> dismissAllAlerts() => _call(() async {
        rust.BridgeError? first;
        for (final n in [..._notifs.values.where((n) => !n.isOngoing)]) {
          try {
            if (!n.key.startsWith(_testPrefix)) await notifications.dismissNotification(key: n.key);
            _notifs.remove(n.key);
          } on rust.BridgeError catch (e) {
            first ??= e;
          }
        }
        _publishAlerts();
        if (first != null) throw first;
      });

  @override
  Future<void> sendTestAlert() async {
    _requireOnline();
    const title = 'Test alert', text = 'Your Conduit verification code is 482913.';
    final key = '$_testPrefix${++_testCount}';
    _notifs[key] = notifications.Notif(
      key: key,
      package: companionPackageName,
      appLabel: 'Conduit',
      postTimeMs: _now().millisecondsSinceEpoch,
      isOngoing: false,
      isSilent: false,
      isCall: false,
      isSensitive: false,
      redacted: false,
      title: title,
      text: text,
      otp: notifications.extractOtp(title: title, text: text),
      actions: const [],
    );
    _publishAlerts();
  }

  @override
  Future<void> copyAlertOtp(String alertId) => _call(() async {
        final code = _notifs[alertId]?.otp;
        if (code == null) throw const ConduitFailure.notFound();
        await pc.pcClipSetText(text: code, concealed: true);
      });

  // Calls: no caller here, by design of the contract.

  void _onCall(device.Call c) {
    final phase = switch (c.phase) {
      device.CallPhase.idle => CallPhase.idle,
      device.CallPhase.ringing => CallPhase.ringing,
      device.CallPhase.offHook => CallPhase.active,
    };
    // A device without calls has nothing to turn on.
    _setCall(phase, sinceMs: c.sinceMs, shared: !c.supported || (c.enabled && c.permissionGranted), canControl: c.canControl || phase == CallPhase.idle);
  }

  void _setCall(CallPhase phase, {int sinceMs = 0, bool shared = true, bool canControl = true}) {
    if (_disposed || (phase, shared, canControl) == (_callState.phase, _callState.shared, _callState.canControl)) return;
    final since = sinceMs > 0 ? DateTime.fromMillisecondsSinceEpoch(sinceMs, isUtc: true) : _now();
    _callState = CallState(phase: phase, since: since, sequence: _nextSequence(), shared: shared, canControl: canControl);
    _callOut.add(_callState);
  }

  @override
  Future<void> answerCall() => _call(() async {
        _requireOnline();
        if (_callState.phase != CallPhase.ringing) throw const ConduitFailure(FailureCode.conflict, 'No call is ringing.');
        await device.callControl(answer: true);
      });

  @override
  Future<void> declineCall() => _call(() async {
        if (_callState.phase == CallPhase.idle) return;
        await device.callControl(answer: false);
      });
}
