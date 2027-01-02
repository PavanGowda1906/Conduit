// FakeConduitApi scenarios (Master Plan §9.8). Each scenario builds the starting world the fake runs from:
// capabilities, session, phones, alerts, files, apps, sessions and settings, all consistent with each other.
// Every value is synthetic: no real phone, serial, number, message, network name or person.

import 'models.dart';

/// Mutable state a [FakeConduitApi] owns. Scenarios fill it; the fake changes it as calls arrive.
class FakeWorld {
  FakeWorld({required this.now});

  final DateTime now;

  HostCapabilities capabilities = windows11Capabilities;
  late SessionSnapshot session = SessionSnapshot(
    sequence: 0,
    epoch: 0,
    route: ConnectionRoute.disconnected,
    phase: SessionPhase.idle,
    since: now,
    usbPresent: false,
    wirelessMode: false,
  );
  late UsbPresence usb = UsbPresence(attached: false, companionPresent: false, changedAt: now);
  List<PairedPhone> phones = [];
  String? activePhoneId;
  List<LanEndpoint> lanEndpoints = [];
  List<NetworkAdapter> adapters = demoAdapters;
  String? lanLocalAddress;
  BleStatus ble = const BleStatus(available: true, finding: false, adapterName: 'Bluetooth LE adapter');

  List<AlertItem> alerts = [];
  int quietCount = 0;
  bool listenerHealthy = true;
  late CallState call = CallState(phase: CallPhase.idle, since: now, sequence: 0);

  late ClipboardStatus clipboard = const ClipboardStatus(enabled: true);
  Telemetry? telemetry;
  NowPlaying? nowPlaying;

  /// Directory path -> children. Paths are POSIX under /sdcard.
  Map<String, List<VfsEntry>> files = {};
  bool filesPermissionDenied = false;
  List<TransferInfo> transfers = [];

  /// Transfers that fail when they reach this fraction (scenario `transfersRunning`).
  Map<String, double> failTransfersAt = {};
  List<AppEntry> apps = [];

  late MirrorState mirror = MirrorState(kind: MirrorKind.mirror, phase: MirrorPhase.idle, since: now);
  late MirrorState camera = MirrorState(kind: MirrorKind.camera, phase: MirrorPhase.idle, since: now);
  ScrcpyStatus scrcpy = const ScrcpyStatus(available: true, version: '5.0.1', pathValid: true, bundledHashOk: true);
  AdbBridgeInfo adbBridge = const AdbBridgeInfo(supported: true, running: false);
  WirelessScrcpyStatus wireless = const WirelessScrcpyStatus(state: WirelessScrcpyState.unavailable, detailCode: 'phoneOffline');

  PcModeState pcMode = const PcModeState(active: false, phase: MirrorPhase.idle);
  List<AppWindowInfo> appWindows = [];
  DeviceLevels levels = const DeviceLevels(levelsAvailable: false, volumeAvailable: false, brightnessAvailable: false);
  RemotePcState remotePc = const RemotePcState(active: false, phase: MirrorPhase.idle);
  List<SurfaceInfo> surfaces = [];

  late PowerState power = PowerState(suspended: false, onBattery: false, keepAwakeHeld: false, changedAt: now);
  FocusState focus = const FocusState(mode: FocusMode.normal);
  AppSettings settings = const AppSettings();
  List<Problem> problems = [];

  /// Method name -> failure thrown on every call (scenario `errorScan`).
  Map<String, FailureCode> failures = {};

  /// Scripted events, scheduled when the fake starts: delay -> action on the fake's world.
  final List<FakeTimeline> timeline = [];

  bool get connected => session.phase == SessionPhase.connected;
}

/// An action the fake runs after [after] of fake time.
class FakeTimeline {
  const FakeTimeline(this.after, this.action);

  final Duration after;
  final String action;
}

// Timeline actions the fake understands.
const timelineUsbOffer = 'usbOffer';
const timelineAlert = 'alert';
const timelineClipboardFromPhone = 'clipboardFromPhone';
const timelineClipboardToPhone = 'clipboardToPhone';
const timelineRemoveActivePhone = 'removeActivePhone';

const windows11Capabilities = HostCapabilities(
  windowsMajor: 10,
  windowsBuild: 26100,
  isWindows11: true,
  windowsHelloAvailable: true,
  bleAvailable: true,
  bleAdapterName: 'Bluetooth LE adapter',
  systemToastAvailable: true,
  smtcAvailable: true,
  remotePcAudioAvailable: true,
);

const windows10Capabilities = HostCapabilities(
  windowsMajor: 10,
  windowsBuild: 19045,
  isWindows11: false,
  supportLevel: SupportLevel.bestEffort,
);

const demoAdapters = [
  NetworkAdapter(index: 12, name: 'Ethernet', description: 'Wired network adapter', isWired: true, isUp: true, addresses: ['192.168.50.20'], gateway: '192.168.50.1'),
  NetworkAdapter(index: 7, name: 'Wi-Fi', description: 'Wireless network adapter', isWired: false, isUp: true, addresses: ['192.168.50.21'], gateway: '192.168.50.1'),
];

const demoPhoneId = 'phone-demo-1';

/// Every scenario name from §9.8, in plan order.
const fakeScenarioNames = [
  'disconnected', 'pairedOffline', 'connectedUsb', 'connectedWifi', //
  'pairingCode', 'pairingQr', 'zeroClickOffer', 'multiPhone', 'ringingCall',
  'alertsBurst', 'alertsQuietHours', 'focusAssistQueue', 'clipboardActive',
  'filesSmall', 'filesEmpty', 'filesPermissionDenied', 'transfersRunning',
  'mirrorRunning', 'cameraRunning', 'wirelessNeedsCable', 'pcModeRunning', 'remotePcConsent',
  'demo', 'windows10Fallbacks', 'errorScan',
];

/// The representative action that surfaces each [FailureCode] in `errorScan`.
const errorScanFailures = {
  'connect': FailureCode.adbNotFound,
  'probeNow': FailureCode.hostUnavailable,
  'disconnect': FailureCode.connectionFailed,
  'ping': FailureCode.timeout,
  'setActivePhone': FailureCode.notPaired,
  'submitPairingCode': FailureCode.pairingFailed,
  'startQrPairing': FailureCode.pairingTimeout,
  'startUsbPairing': FailureCode.adbUnauthorized,
  'sendTextToPhone': FailureCode.phoneOffline,
  'copyClipboardToPhone': FailureCode.phoneBusy,
  'listDirectory': FailureCode.permissionDenied,
  'statFile': FailureCode.notFound,
  'renamePath': FailureCode.conflict,
  'installApk': FailureCode.invalidArgument,
  'cancelTransfer': FailureCode.cancelled,
  'startPcMode': FailureCode.unsupported,
  'launchApp': FailureCode.usbRequired,
  'enqueueDownload': FailureCode.storageFull,
  'startRemotePc': FailureCode.notSupported,
  'runDiagnostics': FailureCode.internal,
};

/// Builds the world for [name]. Throws [ArgumentError] for an unknown name.
FakeWorld buildScenario(String name, DateTime now) {
  final w = FakeWorld(now: now);
  switch (name) {
    case 'disconnected':
      _noPhones(w);
    case 'pairingCode' || 'pairingQr':
      _noPhones(w);
      _usbAttached(w, companion: true);
    case 'zeroClickOffer':
      _noPhones(w);
      _usbAttached(w, companion: true);
      w.timeline.add(const FakeTimeline(Duration(seconds: 1), timelineUsbOffer));
    case 'pairedOffline':
      _paired(w);
      w.session = w.session.copyWith(phoneId: demoPhoneId, route: ConnectionRoute.searching, phase: SessionPhase.backoff, lastError: FailureCode.phoneOffline);
      w.wireless = const WirelessScrcpyStatus(state: WirelessScrcpyState.unavailable, detailCode: 'phoneOffline');
    case 'connectedUsb':
      _connected(w, ConnectionRoute.usb);
      _alerts(w);
      _files(w);
    case 'connectedWifi':
      _connected(w, ConnectionRoute.wifiLan);
      _alerts(w);
      _files(w);
    case 'multiPhone':
      _connected(w, ConnectionRoute.usb);
      w.phones = [
        PairedPhone(id: demoPhoneId, label: 'Demo Phone', model: 'Android phone', androidVersion: '16', lastSeen: now, isActive: true, wirelessEnabled: true),
        PairedPhone(id: 'phone-demo-2', label: 'Work Phone', model: 'Android phone', androidVersion: '14', lastSeen: now.subtract(const Duration(hours: 3)), isActive: false, wirelessEnabled: true),
        PairedPhone(id: 'phone-demo-3', label: 'Old Tablet', model: 'Android tablet', androidVersion: '11', lastSeen: now.subtract(const Duration(days: 9)), isActive: false, wirelessEnabled: false),
      ];
      w.timeline.add(const FakeTimeline(Duration(seconds: 30), timelineRemoveActivePhone));
    case 'ringingCall':
      _connected(w, ConnectionRoute.usb);
      w.call = CallState(phase: CallPhase.ringing, since: now, sequence: 1);
    case 'alertsBurst':
      _connected(w, ConnectionRoute.usb);
      _alerts(w);
      for (var i = 1; i <= 8; i++) {
        w.timeline.add(FakeTimeline(Duration(seconds: 2 * i), timelineAlert));
      }
    case 'alertsQuietHours':
      _connected(w, ConnectionRoute.usb);
      _alerts(w);
      w.quietCount = 3;
      w.focus = const FocusState(mode: FocusMode.quietHours);
    case 'focusAssistQueue':
      _connected(w, ConnectionRoute.usb);
      _alerts(w);
      w.focus = const FocusState(mode: FocusMode.presentation);
      w.settings = w.settings.apply(const SettingsPatch(alerts: AlertSettingsPatch(focusModeBehavior: FocusBehavior.queue)));
      for (var i = 1; i <= 3; i++) {
        w.timeline.add(FakeTimeline(Duration(seconds: 3 * i), timelineAlert));
      }
    case 'clipboardActive':
      _connected(w, ConnectionRoute.usb);
      w.clipboard = ClipboardStatus(enabled: true, lastDirection: ClipboardDirection.fromPhone, lastKind: ClipboardKind.text, lastAt: now);
      w.timeline
        ..add(const FakeTimeline(Duration(seconds: 3), timelineClipboardToPhone))
        ..add(const FakeTimeline(Duration(seconds: 6), timelineClipboardFromPhone));
    case 'filesSmall':
      _connected(w, ConnectionRoute.usb);
      _files(w);
    case 'filesEmpty':
      _connected(w, ConnectionRoute.usb);
      w.files = {'/sdcard': []};
    case 'filesPermissionDenied':
      _connected(w, ConnectionRoute.usb);
      _files(w);
      w.filesPermissionDenied = true;
      w.problems = [Problem(id: 'allFilesAccess', severity: ProblemSeverity.warn, message: 'All Files Access is off on the phone.', since: now)];
    case 'transfersRunning':
      _connected(w, ConnectionRoute.usb);
      _files(w);
      w.transfers = [
        TransferInfo(id: 't-1', direction: TransferDirection.download, remotePath: '/sdcard/DCIM/Camera/IMG_0001.jpg', localName: 'IMG_0001.jpg', bytesTotal: 4200000, bytesDone: 1000000, state: TransferState.running, startedAt: now, sequence: 1),
        TransferInfo(id: 't-2', direction: TransferDirection.upload, remotePath: '/sdcard/Download/Conduit/slides.pdf', localName: 'slides.pdf', bytesTotal: 9800000, bytesDone: 0, state: TransferState.running, startedAt: now, sequence: 2),
        TransferInfo(id: 't-3', direction: TransferDirection.download, remotePath: '/sdcard/Movies/clip.mp4', localName: 'clip.mp4', bytesTotal: 52000000, bytesDone: 0, state: TransferState.queued, startedAt: now, sequence: 3),
        TransferInfo(id: 't-0', direction: TransferDirection.download, remotePath: '/sdcard/Documents/notes.txt', localName: 'notes.txt', bytesTotal: 2400, bytesDone: 2400, state: TransferState.done, startedAt: now.subtract(const Duration(minutes: 5)), finishedAt: now.subtract(const Duration(minutes: 5)), sequence: 0),
      ];
      w.failTransfersAt = {'t-2': 0.6};
    case 'mirrorRunning':
      _connected(w, ConnectionRoute.usb);
      w.mirror = MirrorState(sessionId: 'mirror-1', kind: MirrorKind.mirror, phase: MirrorPhase.running, since: now, recording: true, recordElapsed: Duration.zero, windowTitle: 'Demo Phone', options: const MirrorOptions(maxSize: 1920, maxFps: 60));
      w.surfaces = [const SurfaceInfo(surfaceId: 'mirror-1', kind: SurfaceKind.screen, phoneId: demoPhoneId, width: 1080, height: 2400, active: true)];
    case 'cameraRunning':
      _connected(w, ConnectionRoute.usb);
      w.camera = MirrorState(sessionId: 'camera-1', kind: MirrorKind.camera, phase: MirrorPhase.running, since: now, windowTitle: 'Demo Phone camera');
    case 'wirelessNeedsCable':
      _connected(w, ConnectionRoute.wifiLan);
      w.wireless = const WirelessScrcpyStatus(state: WirelessScrcpyState.needsCable, detailCode: 'armNeedsUsbOnce', ssid: true);
    case 'pcModeRunning':
      _connected(w, ConnectionRoute.usb);
      w.pcMode = const PcModeState(active: true, sessionId: 'pc-1', virtualDisplayId: 7, monitorIndex: 0, phase: MirrorPhase.running, windowCount: 2);
      w.appWindows = const [
        AppWindowInfo(windowId: 'win-1', packageName: 'com.example.notes', title: 'Notes', displayId: 7, bounds: WindowBounds(x: 40, y: 40, w: 900, h: 700), isFocused: true),
        AppWindowInfo(windowId: 'win-2', packageName: 'com.example.browser', title: 'Browser', displayId: 7, bounds: WindowBounds(x: 980, y: 40, w: 900, h: 700)),
      ];
    case 'remotePcConsent':
      _connected(w, ConnectionRoute.wifiLan);
      w.remotePc = const RemotePcState(active: false, phase: MirrorPhase.starting, monitorCount: 2, selectedMonitor: 0);
    case 'demo':
      _connected(w, ConnectionRoute.usb);
      _alerts(w);
      _files(w);
      w.timeline.add(const FakeTimeline(Duration(seconds: 20), timelineAlert));
    case 'windows10Fallbacks':
      _connected(w, ConnectionRoute.usb);
      _alerts(w);
      _files(w);
      w.capabilities = windows10Capabilities;
      w.ble = const BleStatus(available: false, finding: false, lastResult: 'noAdapter');
      w.settings = w.settings.apply(const SettingsPatch(mirror: MirrorSettingsPatch(engine: MirrorEngine.scrcpy)));
    case 'errorScan':
      _connected(w, ConnectionRoute.usb);
      _files(w);
      w.failures = Map.of(errorScanFailures);
    default:
      throw ArgumentError.value(name, 'name', 'Unknown fake scenario. Known: ${fakeScenarioNames.join(', ')}');
  }
  return w;
}

void _noPhones(FakeWorld w) {
  w.phones = [];
  w.activePhoneId = null;
  w.session = w.session.copyWith(route: ConnectionRoute.disconnected, phase: SessionPhase.idle);
}

void _usbAttached(FakeWorld w, {required bool companion}) {
  w.usb = UsbPresence(attached: true, companionPresent: companion, changedAt: w.now);
  w.session = w.session.copyWith(usbPresent: true, route: ConnectionRoute.searching);
}

void _paired(FakeWorld w) {
  w.phones = [PairedPhone(id: demoPhoneId, label: 'Demo Phone', model: 'Android phone', androidVersion: '16', lastSeen: w.now.subtract(const Duration(hours: 1)), isActive: true, wirelessEnabled: true)];
  w.activePhoneId = demoPhoneId;
  w.settings = w.settings.apply(const SettingsPatch(activePhoneId: demoPhoneId));
}

void _connected(FakeWorld w, ConnectionRoute route) {
  _paired(w);
  final usb = route == ConnectionRoute.usb;
  w.phones = [w.phones.first.copyWith(lastSeen: w.now)];
  if (usb) _usbAttached(w, companion: true);
  w.session = SessionSnapshot(
    sequence: 1,
    epoch: 1,
    phoneId: demoPhoneId,
    route: route,
    phase: SessionPhase.connected,
    since: w.now,
    usbPresent: usb,
    wirelessMode: true,
    lanLocalAddress: usb ? null : '192.168.50.20',
  );
  w.lanLocalAddress = usb ? null : '192.168.50.20';
  w.lanEndpoints = const [LanEndpoint(host: '192.168.50.30', port: 27777, source: LanSource.mdns)];
  w.telemetry = Telemetry(batteryPercent: 76, charging: usb, network: PhoneNetwork.wifi, signal: 3, wifiSsidKnown: true, storageFreeBytes: 41000000000, storageTotalBytes: 128000000000, updatedAt: w.now, sequence: 1);
  w.nowPlaying = NowPlaying(
    metadata: const MediaMetadata(title: 'Morning Run', artist: 'Sample Artist', album: 'Demo Mix', duration: Duration(minutes: 3, seconds: 42), position: Duration(minutes: 1, seconds: 5), isPlaying: true, canSeek: true, canNext: true, canPrev: true),
    updatedAt: w.now,
    sequence: 1,
  );
  w.levels = const DeviceLevels(mediaVolume: 60, mediaVolumeMax: 100, brightness: 45, levelsAvailable: true, volumeAvailable: true, brightnessAvailable: true);
  w.wireless = usb
      ? const WirelessScrcpyStatus(state: WirelessScrcpyState.ready, ssid: true)
      : const WirelessScrcpyStatus(state: WirelessScrcpyState.ready, ssid: true);
  w.apps = demoApps;
}

void _alerts(FakeWorld w) {
  w.alerts = [
    AlertItem(id: 'a-1', phoneId: demoPhoneId, packageName: 'com.example.messages', appLabel: 'Messages', title: 'Sam', body: 'Lunch at 1?', when: w.now.subtract(const Duration(minutes: 2))),
    AlertItem(id: 'a-2', phoneId: demoPhoneId, packageName: 'com.example.bank', appLabel: 'Bank', title: 'Sign-in code', body: 'Your code is 482913', when: w.now.subtract(const Duration(minutes: 4)), otp: '482913', isSensitive: true),
    AlertItem(id: 'a-3', phoneId: demoPhoneId, packageName: 'com.example.music', appLabel: 'Music', title: 'Now playing', body: 'Morning Run', when: w.now.subtract(const Duration(minutes: 9)), isOngoing: true, isSilent: true, kind: AlertKind.silent),
    AlertItem(id: 'a-4', phoneId: demoPhoneId, packageName: 'com.example.mail', appLabel: 'Mail', title: 'Weekly report', body: 'The numbers are in.', when: w.now.subtract(const Duration(hours: 2)), isStale: true),
  ];
}

void _files(FakeWorld w) {
  final t = w.now.subtract(const Duration(days: 1));
  VfsEntry dir(String path, int children) => VfsEntry(path: path, name: path.split('/').last, isDirectory: true, modified: t, childCount: children);
  VfsEntry file(String path, int size, String mime, {bool media = false}) =>
      VfsEntry(path: path, name: path.split('/').last, isDirectory: false, size: size, modified: t, mime: mime, isMedia: media, hasThumbnail: media && mime.startsWith('image/'));
  w.files = {
    '/sdcard': [dir('/sdcard/DCIM', 1), dir('/sdcard/Download', 2), dir('/sdcard/Documents', 2), dir('/sdcard/Music', 1), dir('/sdcard/Movies', 1)],
    '/sdcard/DCIM': [dir('/sdcard/DCIM/Camera', 3)],
    '/sdcard/DCIM/Camera': [
      file('/sdcard/DCIM/Camera/IMG_0001.jpg', 4200000, 'image/jpeg', media: true),
      file('/sdcard/DCIM/Camera/IMG_0002.jpg', 3900000, 'image/jpeg', media: true),
      file('/sdcard/DCIM/Camera/VID_0003.mp4', 61000000, 'video/mp4', media: true),
    ],
    '/sdcard/Download': [dir('/sdcard/Download/Conduit', 0), file('/sdcard/Download/manual.pdf', 880000, 'application/pdf')],
    '/sdcard/Download/Conduit': [],
    '/sdcard/Documents': [file('/sdcard/Documents/notes.txt', 2400, 'text/plain'), file('/sdcard/Documents/budget.xlsx', 18000, 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet')],
    '/sdcard/Music': [file('/sdcard/Music/Morning Run.mp3', 5600000, 'audio/mpeg', media: true)],
    '/sdcard/Movies': [file('/sdcard/Movies/clip.mp4', 52000000, 'video/mp4', media: true)],
  };
}

const demoApps = [
  AppEntry(packageName: 'com.example.messages', label: 'Messages', versionName: '4.2', isSystem: false, isRunning: true, hasIcon: true),
  AppEntry(packageName: 'com.example.notes', label: 'Notes', versionName: '2.0.1', isSystem: false, isRunning: false, hasIcon: true),
  AppEntry(packageName: 'com.example.browser', label: 'Browser', versionName: '120.0', isSystem: false, isRunning: true, hasIcon: true),
  AppEntry(packageName: 'com.example.music', label: 'Music', versionName: '8.1', isSystem: false, isRunning: true, hasIcon: true),
  AppEntry(packageName: 'com.example.camera', label: 'Camera', versionName: '1.0', isSystem: true, isRunning: false, hasIcon: true),
  AppEntry(packageName: 'com.conduit.companion', label: 'Conduit', versionName: '2026.12', isSystem: false, isRunning: true, hasIcon: true),
];
