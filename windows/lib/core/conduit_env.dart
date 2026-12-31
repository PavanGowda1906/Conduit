// The contract-based app environment: one ConduitApi, one LiveValue per live domain, the settings, and
// small app-wide UI state. Depends on ConduitApi only (no generated Rust code, no platform plugins).

import 'dart:async';

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../bridge/conduit_api.dart';
import 'failure_copy.dart';
import 'live_value.dart';

class ConduitEnv extends ChangeNotifier {
  ConduitEnv(this.api);

  final ConduitApi api;

  /// Results of user actions, shown at the bottom of the window.
  final messages = Messenger();

  HostCapabilities capabilities = const HostCapabilities(windowsMajor: 10, windowsBuild: 0, isWindows11: false);
  AppInfo? appInfo;
  bool started = false;

  late final session = LiveValue<SessionSnapshot>(api.session, api.sessionSnapshot, sequenceOf: (v) => v.sequence);
  late final phones = LiveValue<PhoneRoster>(api.phones, api.phoneRoster, sequenceOf: (v) => v.sequence);
  late final alerts = LiveValue<AlertSnapshot>(api.alerts, api.alertSnapshot, sequenceOf: (v) => v.sequence);
  late final call = LiveValue<CallState>(api.call, api.callSnapshot, sequenceOf: (v) => v.sequence);
  late final clipboard = LiveValue<ClipboardStatus>(api.clipboard, api.clipboardStatus);
  late final telemetry = LiveValue<Telemetry>(api.telemetry, api.telemetrySnapshot, sequenceOf: (v) => v.sequence);
  late final nowPlaying = LiveValue<NowPlaying>(api.nowPlaying, api.nowPlayingSnapshot, sequenceOf: (v) => v.sequence);
  late final transfers = LiveValue<List<TransferInfo>>(api.transfers, api.transferHistory);
  late final apps = LiveValue<List<AppEntry>>(api.apps, () => api.listApps());
  late final mirror = LiveValue<MirrorState>(api.mirror, api.mirrorSnapshot);
  late final camera = LiveValue<MirrorState>(api.camera, api.cameraSnapshot);
  late final pcMode = LiveValue<PcModeState>(api.pcMode, api.pcModeSnapshot);
  late final appWindows = LiveValue<List<AppWindowInfo>>(api.appWindows, api.appWindowsSnapshot);
  late final deviceLevels = LiveValue<DeviceLevels>(api.deviceLevels, api.deviceLevelsSnapshot);
  late final remotePc = LiveValue<RemotePcState>(api.remotePc, api.remotePcSnapshot);
  late final surfaces = LiveValue<List<SurfaceInfo>>(api.surfaces, api.listSurfaces);
  late final wirelessScrcpy = LiveValue<WirelessScrcpyStatus>(api.wirelessScrcpy, api.wirelessScrcpyStatus);
  late final ble = LiveValue<BleStatus>(api.ble, api.bleStatus);
  late final power = LiveValue<PowerState>(api.power, api.powerSnapshot);
  late final focus = LiveValue<FocusState>(api.focus, api.focusSnapshot);
  late final settings = LiveValue<AppSettings>(api.settingsStream, api.getSettings);

  /// Domains every screen may need; started once at boot.
  List<LiveValue<Object?>> get _core => [session, phones, settings, alerts, call, clipboard, telemetry, nowPlaying, power, focus];

  /// Domains that need an online phone; (re)started when the session comes online.
  List<LiveValue<Object?>> get _phoneDomains => [transfers, apps, mirror, camera, pcMode, appWindows, deviceLevels, remotePc, surfaces, wirelessScrcpy, ble];

  /// Problems from the core, newest first (the Activity page).
  final List<Problem> problems = [];

  /// Phone handoffs and shares waiting for the user's decision, whatever page was open when they arrived.
  /// In memory only; removed once answered.
  final List<HandoffRequest> pendingHandoffs = [];
  final List<IncomingShare> pendingShares = [];
  final List<StreamSubscription<Object?>> _subs = [];
  bool _wasOnline = false;

  /// Current settings, or the defaults before the first read.
  AppSettings get currentSettings => settings.value ?? const AppSettings();

  SessionSnapshot? get currentSession => session.value;

  bool get online => session.value?.isOnline ?? false;

  int get unreadAlerts => alerts.value?.items.where((a) => !a.isOngoing && !a.isStale).length ?? 0;

  Future<void> start() async {
    if (started) return;
    started = true;
    capabilities = await api.initialize();
    appInfo = await api.appInfo();
    _subs.add(api.problems.listen((p) {
      problems.removeWhere((x) => x.id == p.id);
      problems.insert(0, p);
      notifyListeners();
    }));
    _subs
      ..add(api.incomingHandoff.listen((h) {
        pendingHandoffs.add(h);
        notifyListeners();
      }))
      ..add(api.incomingShares.listen((s) {
        pendingShares.add(s);
        notifyListeners();
      }));
    session.addListener(_onSession);
    await Future.wait([for (final d in _core) d.start()]);
    _onSession();
    notifyListeners();
  }

  void _onSession() {
    final online = this.online;
    if (online && !_wasOnline) {
      for (final d in _phoneDomains) {
        unawaited(d.start());
      }
    }
    _wasOnline = online;
  }

  void resolveHandoff(HandoffRequest h) {
    if (pendingHandoffs.remove(h)) notifyListeners();
  }

  void resolveShare(IncomingShare s) {
    if (pendingShares.remove(s)) notifyListeners();
  }

  /// Applies [patch]; the settings LiveValue updates from the stream.
  Future<AppSettings> updateSettings(SettingsPatch patch) => api.updateSettings(patch);

  @override
  void dispose() {
    session.removeListener(_onSession);
    for (final s in _subs) {
      s.cancel();
    }
    for (final d in [..._core, ..._phoneDomains]) {
      d.dispose();
    }
    messages.dispose();
    unawaited(api.dispose());
    super.dispose();
  }
}

/// Provides the [ConduitEnv] to the tree.
class ConduitScope extends InheritedNotifier<ConduitEnv> {
  const ConduitScope({super.key, required ConduitEnv env, required super.child}) : super(notifier: env);

  static ConduitEnv of(BuildContext context) => context.dependOnInheritedWidgetOfExactType<ConduitScope>()!.notifier!;

  /// Without subscribing to changes (for callbacks).
  static ConduitEnv read(BuildContext context) => context.getInheritedWidgetOfExactType<ConduitScope>()!.notifier!;
}

extension ConduitContext on BuildContext {
  ConduitEnv get env => ConduitScope.of(this);
  ConduitEnv get envRead => ConduitScope.read(this);
}
