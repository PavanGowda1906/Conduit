// Stands in for the generated bindings: no Rust library is loaded, and each test says what the phone does.

import 'dart:async';
import 'dart:typed_data';

import 'package:conduit_windows/src/rust/api/adb_bridge.dart' as bridge;
import 'package:conduit_windows/src/rust/api/apps.dart' as apps;
import 'package:conduit_windows/src/rust/api/client.dart' as client;
import 'package:conduit_windows/src/rust/api/device.dart' as device;
import 'package:conduit_windows/src/rust/api/discovery.dart' as discovery;
import 'package:conduit_windows/src/rust/api/files.dart' as files;
import 'package:conduit_windows/src/rust/api/incoming.dart' as incoming;
import 'package:conduit_windows/src/rust/api/mirror.dart' as mirror;
import 'package:conduit_windows/src/rust/api/notifications.dart' as rn;
import 'package:conduit_windows/src/rust/api/pc_clipboard.dart' as pc;
import 'package:conduit_windows/src/rust/api/pc_mode.dart' as pcm;
import 'package:conduit_windows/src/rust/api/platform.dart' as platform;
import 'package:conduit_windows/src/rust/api/remote_pc.dart' as remote;
import 'package:conduit_windows/src/rust/api/shell.dart' as shell;
import 'package:conduit_windows/src/rust/api/system.dart' as sys;
import 'package:conduit_windows/src/rust/api/types.dart' as rust;
import 'package:conduit_windows/src/rust/frb_generated.dart';

const pairLink = 'conduit://pair?v=1&tok=abc';

rust.BridgeError bridgeError(rust.ErrorKind k) => rust.BridgeError(kind: k, message: r'C:\Users\someone', status: 0);

class RustStandIn implements RustLibApi {
  RustStandIn();

  /// A fresh one behind RustLib, which takes one at a time.
  factory RustStandIn.install() {
    RustLib.dispose();
    final s = RustStandIn();
    RustLib.initMock(api: s);
    return s;
  }

  final calls = <String>[];
  List<rust.SavedPhone> phones = [];
  bool hasClient = false;
  bool usbEnabled = false;
  String stored = '{"oldKey":1}';
  Completer<rust.HeldPairing> held = Completer();
  Object? confirmError;
  Completer<void>? confirmGate;
  StreamController<client.SessionInfo> session = StreamController();
  final offers = StreamController<rust.UsbOffer>.broadcast();
  sys.TransportMode? mode;

  // Mirror and wireless scrcpy.
  bool scrcpyGenuine = true;
  final windows = <String, (mirror.MirrorSpec, StreamController<mirror.MirrorEvent>)>{};
  List<mirror.PhoneCamera> cameras = const [];
  bridge.AdbBridgeState wireless = const bridge.AdbBridgeState(supported: true, enabled: false, ready: false);
  StreamController<bridge.AdbBridgeState> bridgeStates = StreamController();
  Object? armError;

  /// Ends a window the way scrcpy did.
  Future<void> endWindow(String id, mirror.MirrorEnd end, {String? recording}) async {
    final c = windows.remove(id)!.$2;
    c.add(mirror.MirrorEvent(shown: false, end: end, recording: recording));
    await c.close();
  }

  @override
  Future<mirror.ScrcpyInfo> crateApiMirrorScrcpyInfo() async => mirror.ScrcpyInfo(available: true, version: '5.0.1', genuine: scrcpyGenuine);
  @override
  Stream<mirror.MirrorEvent> crateApiMirrorMirrorStart({required String id, required mirror.MirrorSpec spec}) {
    final c = StreamController<mirror.MirrorEvent>();
    windows[id] = (spec, c);
    return c.stream;
  }

  @override
  Future<void> crateApiMirrorMirrorStop({required String id}) async {
    calls.add('mirrorStop');
    final w = windows[id];
    if (w != null) await endWindow(id, mirror.MirrorEnd.closed, recording: w.$1.recordAs == null ? null : '${w.$1.recordAs}.mp4');
  }

  @override
  Future<sys.Permissions> crateApiSystemGetPermissions() async =>
      const sys.Permissions(notificationListenerGranted: true, notificationListenerBound: true, postNotificationsGranted: true, allFilesAccess: false);

  // Only on Windows.
  platform.HelloState hello = platform.HelloState.ready;
  bool? helloAnswer = true;
  bool sendTo = false;
  shell.TaskbarBadge badge = shell.TaskbarBadge.none;
  List<String> jumpList = const [];
  List<platform.PcCheck> pcChecks = const [platform.PcCheck(id: 'adb', label: 'adb', state: platform.PcCheckState.ok, detail: '37.0.0')];
  List<shell.ShellSignal> launched = const [];

  @override
  Future<platform.HelloState> crateApiPlatformHelloState() async => hello;
  @override
  Future<bool?> crateApiPlatformHelloAsk({required String why}) async {
    calls.add('hello');
    return helloAnswer;
  }

  @override
  Future<bool> crateApiPlatformSendToEnabled() async => sendTo;
  @override
  Future<bool> crateApiPlatformSetSendTo({required bool on_}) async {
    sendTo = on_;
    return true;
  }

  @override
  Future<List<platform.PcCheck>> crateApiPlatformPcChecks() async => pcChecks;
  @override
  List<shell.ShellSignal> crateApiPlatformLaunchSignals({required List<String> args}) => launched;

  // Remote PC.
  StreamController<remote.RemotePcNews> remoteNews = StreamController();
  bool remotePageOpen = false;

  @override
  Stream<remote.RemotePcNews> crateApiRemotePcWatchRemotePc() => (remoteNews = StreamController()).stream;
  @override
  Future<bool> crateApiRemotePcAllowRemotePc({required int monitor}) async {
    calls.add('allowRemotePc $monitor');
    return remotePageOpen;
  }

  @override
  Future<void> crateApiRemotePcEndRemotePc() async => calls.add('endRemotePc');
  @override
  Future<int> crateApiPcModeMonitorCount() async => 2;

  // PC Mode, app windows, levels.
  pcm.PcModeSpec? pcSpec;
  StreamController<pcm.PcModeEvent>? pcEvents;
  String? inFront;
  pcm.PhoneLevels? levels;

  @override
  Stream<pcm.PcModeEvent> crateApiPcModePcModeStart({required String id, required pcm.PcModeSpec spec}) {
    pcSpec = spec;
    return (pcEvents = StreamController()).stream;
  }

  @override
  Future<void> crateApiPcModePcModeStop({required String id}) async {
    calls.add('pcModeStop');
    pcEvents!.add(const pcm.PcModeEvent(end: mirror.MirrorEnd.closed));
  }

  @override
  Future<void> crateApiPcModePcModeOpen({required String package}) async => calls.add('pcOpen $package');
  @override
  Future<void> crateApiPcModePcModeFocus({required int windowId}) async => calls.add('pcFocus $windowId');
  @override
  Future<void> crateApiPcModePcModeClose({required int windowId}) async => calls.add('pcClose $windowId');
  @override
  Future<void> crateApiPcModeRestorePhoneSettings() async => calls.add('restoreSettings');
  @override
  Future<pcm.PhoneLevels> crateApiPcModePhoneLevels() async => levels ?? (throw bridgeError(rust.ErrorKind.needsUsb));
  @override
  Future<pcm.PhoneLevels> crateApiPcModeSetPhoneVolume({required int percent}) async => levels = pcm.PhoneLevels(volume: percent, volumeSteps: 15, brightness: levels?.brightness);
  @override
  Future<pcm.PhoneLevels> crateApiPcModeSetPhoneBrightness({required int percent}) async => throw bridgeError(rust.ErrorKind.platform);
  @override
  Future<List<mirror.OpenWindow>> crateApiMirrorMirrorWindows() async => [for (final id in windows.keys) mirror.OpenWindow(id: id, inFront: id == inFront)];
  @override
  Future<void> crateApiMirrorMirrorFocus({required String id}) async {
    calls.add('focus');
    inFront = id;
  }

  @override
  Future<void> crateApiMirrorMirrorStopAll() async => calls.add('mirrorStopAll');
  @override
  Future<List<mirror.PhoneCamera>> crateApiMirrorPhoneCameras() async {
    calls.add('phoneCameras');
    return cameras;
  }

  @override
  Future<void> crateApiShellShellKeepAwake({required bool on_}) async => calls.add('keepAwake $on_');
  @override
  Future<bridge.AdbBridgeState> crateApiAdbBridgeAdbBridgeState() async => wireless;
  @override
  Stream<bridge.AdbBridgeState> crateApiAdbBridgeWatchAdbBridge() => (bridgeStates = StreamController()).stream;
  @override
  Future<void> crateApiAdbBridgeArmWireless() async {
    calls.add('arm');
    if (armError case final e?) throw e;
    wireless = const bridge.AdbBridgeState(supported: true, enabled: true, armedPort: 5555, localPort: 51234, ready: true);
  }

  @override
  Future<void> crateApiAdbBridgeResumeWireless() async {
    calls.add('resume');
    wireless = bridge.AdbBridgeState(supported: true, enabled: wireless.enabled, armedPort: 5555, localPort: 51234, ready: true);
  }

  @override
  Future<void> crateApiAdbBridgeReleaseWireless() async => calls.add('release');
  @override
  Future<void> crateApiAdbBridgeDisarmWireless() async {
    calls.add('disarm');
    wireless = const bridge.AdbBridgeState(supported: true, enabled: false, ready: false);
  }

  @override
  Future<List<rust.SavedPhone>> crateApiPairingSavedPhones() async => phones;
  @override
  Future<bool> crateApiPairingStartSavedClient() async => hasClient = phones.isNotEmpty;
  @override
  bool crateApiClientHasClient() => hasClient;
  @override
  Stream<client.SessionInfo> crateApiClientWatchSession() {
    calls.add('watchSession');
    return _likeTheBridge((session = StreamController()).stream);
  }

  @override
  String crateApiClientBridgeVersion() => 'test';
  @override
  String crateApiPrefsLoadPrefs() => stored;
  @override
  Future<void> crateApiPrefsSavePrefs({required String json}) async => stored = json;
  @override
  Future<void> crateApiSystemSetTransportMode({required sys.TransportMode mode}) async => this.mode = mode;
  @override
  Future<void> crateApiSystemSetCableInterface({int? index}) async {}
  @override
  Future<void> crateApiNotificationsSetHideSensitiveApps({required bool enabled}) async {}
  @override
  Future<void> crateApiDiscoveryStartDiscovery() async {}
  @override
  Future<void> crateApiClientDropClient() async => hasClient = false;
  @override
  Future<void> crateApiUsbOffersStopUsbOffers() async => calls.add('stopUsbOffers');
  @override
  bool crateApiUsbOffersUsbPairingEnabled() => usbEnabled;
  @override
  Stream<rust.UsbOffer> crateApiUsbOffersWatchUsbOffers() => _likeTheBridge(offers.stream);

  /// A stream of flutter_rust_bridge is an `async*` loop: `cancel()` only completes when one more event comes or Rust ends
  /// the stream. Whoever awaits it can wait forever.
  Stream<T> _likeTheBridge<T>(Stream<T> events) async* {
    await for (final e in events) {
      yield e;
    }
  }

  @override
  rust.PairingCodeInfo crateApiPairingParsePairingCode({required String code}) =>
      code == pairLink ? const rust.PairingCodeInfo(deviceName: 'Phone', host: '127.0.0.1', port: 1, overUsb: true) : throw bridgeError(rust.ErrorKind.invalidArgument);
  @override
  Future<rust.HeldPairing> crateApiPairingBeginLinkPairing({required String id, required String code, String? usbSerial}) {
    calls.add('beginLink');
    return held.future;
  }

  @override
  Future<rust.HeldPairing> crateApiPairingBeginUsbPairing({required String id, required String offerId}) {
    calls.add('beginUsb $offerId');
    return held.future;
  }

  @override
  List<rust.PairingNetwork> crateApiPairingPairingNetworks() => const [];
  @override
  void crateApiPairingCancelPairing({required String id}) => calls.add('cancel');
  @override
  Future<rust.SavedPhone> crateApiPairingConfirmPairing({required String id}) async {
    calls.add('confirm');
    await confirmGate?.future;
    if (confirmError case final e?) throw e;
    hasClient = true;
    const p = rust.SavedPhone(id: 'peer', name: 'Phone', inUse: true);
    phones = [p];
    return p;
  }

  @override
  Future<void> crateApiPairingForgetPhone({required String id}) async {
    phones = [];
    hasClient = false;
  }

  // D5, D14: the native shell ----------------------------------------------------------------------------
  StreamController<shell.ShellSignal>? shellSignals;
  bool shellWorks = true;
  List<shell.ShellHotkey> hotkeys = [];
  final cards = <String, shell.OverlayCard>{};
  shell.ShellNowPlaying? shownMedia;
  bool startup = false;
  int startupWrites = 0;

  void signal(shell.ShellSignalKind kind, {String text = '', String action = '', List<String> args = const [], int number = 0, shell.PowerInfo? power, shell.FocusKind? focus}) =>
      shellSignals!.add(shell.ShellSignal(kind: kind, text: text, action: action, args: args, number: number, power: power, focus: focus));

  @override
  Stream<shell.ShellSignal> crateApiShellShellStart() {
    if (!shellWorks) return const Stream.empty();
    shellSignals = StreamController();
    signal(shell.ShellSignalKind.power, power: const shell.PowerInfo(suspended: false, onBattery: true, percent: 80, keptAwake: false));
    signal(shell.ShellSignalKind.focus, focus: shell.FocusKind.normal);
    return shellSignals!.stream;
  }

  @override
  Future<void> crateApiClientProbeNow() async => calls.add('probe');
  @override
  Future<void> crateApiShellShellStop() async => calls.add('shellStop');
  @override
  Future<shell.ShellReport> crateApiShellShellConfigure({required List<shell.ShellHotkey> hotkeys, required List<shell.ShellMenuItem> menu, required bool connected, required String tooltip, required shell.TaskbarBadge badge, required List<shell.ShellMenuItem> tasks}) async {
    this.hotkeys = hotkeys;
    this.badge = badge;
    jumpList = [for (final t in tasks) t.id];
    return shell.ShellReport(tray: shellWorks, chords: [for (final h in hotkeys.skip(1)) h.chord], failed: [for (final h in hotkeys.take(1)) h.action]);
  }

  @override
  Future<bool> crateApiShellStartupEnabled() async => startup;
  @override
  Future<bool> crateApiShellSetStartup({required bool on_}) async {
    startupWrites++;
    startup = on_;
    return true;
  }

  @override
  Future<bool> crateApiShellOverlayShow({required shell.OverlayCard spec}) async {
    // Slower than a dismissal: the order must come from the caller.
    await Future<void>.delayed(const Duration(milliseconds: 5));
    cards[spec.id] = spec;
    return shellWorks;
  }

  @override
  Future<bool> crateApiShellOverlayUpdate({required shell.OverlayCard spec}) async {
    if (!cards.containsKey(spec.id)) return false;
    cards[spec.id] = spec;
    return true;
  }

  @override
  Future<void> crateApiShellOverlayDismiss({String? id}) async => id == null ? cards.clear() : cards.remove(id);
  @override
  Future<bool> crateApiShellShellNowPlaying({shell.ShellNowPlaying? media}) async {
    calls.add('shellNowPlaying');
    shownMedia = media;
    return true;
  }

  @override
  Future<bool> crateApiShellShellToast({required shell.ToastKind kind}) async {
    calls.add('toast ${kind.name}');
    return shellWorks;
  }

  // D4, D7 ------------------------------------------------------------------------------------------------
  final notifs = StreamController<rn.NotifEvent>.broadcast();
  final telemetry = StreamController<device.TelemetryEvent>.broadcast();
  rust.BridgeError? dismissError;

  @override
  Stream<rn.NotifEvent> crateApiNotificationsWatchNotifications() => notifs.stream;
  @override
  Future<void> crateApiNotificationsDismissNotification({required String key}) async {
    calls.add('dismiss $key');
    if (dismissError case final e?) throw e;
  }

  @override
  String? crateApiNotificationsExtractOtp({required String title, required String text}) => RegExp(r'\d{6}').stringMatch(text);
  @override
  Stream<device.TelemetryEvent> crateApiDeviceWatchTelemetry() => telemetry.stream;
  @override
  Future<void> crateApiDeviceMediaControl({required device.MediaCommand command}) async => calls.add('media ${command.name}');
  @override
  Future<void> crateApiDevicePlayerSeek({required String package, required int positionMs}) async => calls.add('seek $package $positionMs');
  @override
  Future<void> crateApiDeviceCallControl({required bool answer}) async => calls.add(answer ? 'answer' : 'decline');

  // D6 ----------------------------------------------------------------------------------------------------
  final phoneClips = StreamController<device.ClipPush>.broadcast();
  int token = 1;
  pc.ClipRead pcText = const pc.ClipRead(kind: pc.ClipForPhone.noText);
  pc.RgbaImage? pcImage;
  bool pcConcealed = false;

  /// (text, concealed) written to this PC, and what went to the phone.
  final pcWrites = <(String, bool)>[];
  final pcImages = <(int, int, List<int>)>[];
  final toPhone = <String>[];
  final imagesToPhone = <List<int>>[];

  @override
  Future<void> crateApiDeviceSetClipboardAutosync({required bool enabled}) async => calls.add('autosync $enabled');
  @override
  Stream<device.ClipPush> crateApiDeviceWatchClipboard() => phoneClips.stream;
  @override
  BigInt crateApiPcClipboardPcClipChangeToken() => BigInt.from(token);
  @override
  bool crateApiPcClipboardPcClipIsConcealed() => pcConcealed;
  @override
  Future<pc.ClipRead> crateApiPcClipboardPcClipReadForPhone() async => pcText;
  @override
  Future<pc.RgbaImage?> crateApiPcClipboardPcClipGetImage() async => pcImage;
  @override
  Future<bool> crateApiPcClipboardPcClipClearIfOurs() async {
    calls.add('clearIfOurs');
    return false;
  }

  @override
  Future<void> crateApiPcClipboardPcClipSetText({required String text, required bool concealed}) async {
    token++;
    pcWrites.add((text, concealed));
  }

  @override
  Future<void> crateApiPcClipboardPcClipSetImage({required int width, required int height, required List<int> rgba}) async {
    token++;
    pcImages.add((width, height, rgba));
  }

  @override
  Future<void> crateApiDeviceClipSetText({required String text}) async => toPhone.add(text);
  @override
  Future<void> crateApiDeviceClipSetImage({required String mime, required List<int> bytes}) async => imagesToPhone.add(bytes);

  // D8 ----------------------------------------------------------------------------------------------------

  /// What `stat` finds: true for a folder.
  final tree = <String, bool>{'/sdcard': true, '/sdcard/DCIM': true};
  List<files.PhoneFile> listing = const [];
  final jobs = <String, Completer<BigInt>>{};
  List<files.TransferProgress> running = const [];

  static files.PhoneFile file(String path, {bool dir = false, int size = 1, String mime = ''}) =>
      files.PhoneFile(path: path, name: path.split('/').last, isDir: dir, size: BigInt.from(size), mtimeMs: 1000, mime: mime);

  @override
  Future<files.PhoneFile> crateApiFilesStat({required String path}) async => tree[path] == null ? throw bridgeError(rust.ErrorKind.notFound) : file(path, dir: tree[path]!);
  @override
  Future<files.Storage> crateApiFilesStorageSummary() async => files.Storage(totalBytes: BigInt.from(100), usedBytes: BigInt.from(60), freeBytes: BigInt.from(40), allFilesAccess: true);
  @override
  Future<files.FilePage> crateApiFilesListDir({required String path, required int offset, required int limit}) async {
    calls.add('list $path $offset');
    final page = listing.skip(offset).take(limit).toList();
    return files.FilePage(entries: page, hasMore: offset + page.length < listing.length);
  }

  @override
  Future<void> crateApiFilesMkdir({required String path}) async {
    calls.add('mkdir $path');
    if (tree.containsKey(path)) throw bridgeError(rust.ErrorKind.conflict);
    tree[path] = true;
  }

  Future<BigInt> _job(String id, String what) {
    calls.add(what);
    return (jobs[id] = Completer()).future;
  }

  @override
  Future<BigInt> crateApiFilesRunDownload({required String id, required String remotePath, required String localPath}) => _job(id, 'download $remotePath');
  @override
  Future<files.PhoneFile> crateApiFilesRunUpload({required String id, required String localPath, required String remotePath}) async {
    final n = await _job(id, 'upload $remotePath');
    return file(remotePath, size: n.toInt());
  }

  @override
  void crateApiFilesCancelTransfer({required String id}) => jobs[id]?.completeError(bridgeError(rust.ErrorKind.cancelled));
  @override
  List<files.TransferProgress> crateApiFilesRunningTransfers() => running;

  // D9 ----------------------------------------------------------------------------------------------------
  List<apps.PhoneApp> phoneApps = const [];
  rust.BridgeError? adbError;

  @override
  Future<List<apps.PhoneApp>> crateApiAppsListApps({required bool includeSystem}) async => phoneApps;
  @override
  Future<List<apps.AppIcon>> crateApiAppsFetchAppIcons({required List<String> packages}) async {
    calls.add('icons ${packages.length}');
    return [for (final p in packages) apps.AppIcon(package: p, png: Uint8List.fromList([0x89, 0x50, 0x4E, 0x47, 0, 0, 0, 0]))];
  }

  Future<void> _adb(String what) async {
    calls.add(what);
    if (adbError case final e?) throw e;
  }

  @override
  Future<void> crateApiPhoneAppsOpenAppOnPhone({required String pkg}) => _adb('open $pkg');
  @override
  Future<void> crateApiPhoneAppsStopApp({required String pkg}) => _adb('stop $pkg');
  @override
  Future<void> crateApiPhoneAppsUninstallApp({required String pkg}) => _adb('uninstall $pkg');

  // D10 ---------------------------------------------------------------------------------------------------
  final shares = StreamController<incoming.IncomingShare>.broadcast();
  rust.BridgeError? saveError;

  @override
  Stream<incoming.IncomingShare> crateApiIncomingWatchShares() => shares.stream;
  @override
  Future<void> crateApiIncomingSaveShared({required BigInt shareId, required int index, required String name, required BigInt expectedSize}) async {
    calls.add('save $shareId/$index $name');
    if (saveError case final e?) throw e;
  }

  @override
  Future<void> crateApiIncomingSaveSharedText({required String name, required String text}) async => calls.add('saveText $name');
  @override
  Future<void> crateApiIncomingReleaseShared({required BigInt shareId}) async => calls.add('release $shareId');
  @override
  Future<void> crateApiHandoffOpenWebLink({required String url}) async => calls.add('open $url');
  @override
  Future<void> crateApiHandoffHandoffOpenUrl({required String url}) async => calls.add('sendUrl $url');

  // D2, D3: the search ------------------------------------------------------------------------------------
  final found = StreamController<discovery.DiscoveryInfo>.broadcast();
  final usb = StreamController<bool>.broadcast();
  discovery.BleRadio radio = const discovery.BleRadio(present: true, on_: true, name: 'Radio');

  @override
  Stream<discovery.DiscoveryInfo> crateApiDiscoveryWatchDiscovery() => found.stream;
  @override
  Stream<bool> crateApiClientWatchUsbPresence() => usb.stream;
  @override
  Future<discovery.BleRadio> crateApiDiscoveryBleRadio() async => radio;
  @override
  Future<void> crateApiDiscoverySetBleFind({required bool on_}) async => calls.add('bleFind $on_');
  @override
  Future<void> crateApiDiscoverySetManualAddresses({required List<String> addresses, required int port}) async => calls.add('manual $addresses $port');

  @override
  dynamic noSuchMethod(Invocation i) => throw UnimplementedError('${i.memberName}');
}
