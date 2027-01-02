// Every member of the contract as "not there yet": calls throw notSupported, streams stay silent. RustConduitApi
// extends this and overrides what the Windows host can do, so the app shows an honest "Not available" for the
// rest instead of made-up data.

import 'dart:typed_data';

import 'conduit_api.dart';

abstract class UnwiredConduitApi implements ConduitApi {
  // Typed, because `.catchError` on a Future<Never> refuses a handler that returns nothing.
  static Future<T> _no<T>() => Future.error(const ConduitFailure.notSupported(), StackTrace.empty);

  // D1: lifecycle & capabilities
  @override
  Future<HostCapabilities> initialize() => _no();
  @override
  Future<void> dispose() => _no();
  @override
  Future<AppInfo> appInfo() => _no();
  @override
  Future<HostCapabilities> capabilities() => _no();

  // D2: session & transport
  @override
  Future<SessionSnapshot> sessionSnapshot() => _no();
  @override
  Stream<SessionSnapshot> get session => const Stream.empty();
  @override
  Stream<UsbPresence> get usbPresence => const Stream.empty();
  @override
  Future<void> connect() => _no();
  @override
  Future<void> disconnect() => _no();
  @override
  Future<void> probeNow() => _no();
  @override
  Future<void> setRouteHold(bool hold) => _no();
  @override
  Future<void> setTransportMode(TransportMode mode) => _no();
  @override
  Future<void> setLanEndpoints(List<LanEndpoint> endpoints) => _no();
  @override
  Future<void> setCableInterface(int? interfaceIndex) => _no();
  @override
  Future<void> redialWhenIdle() => _no();
  @override
  Future<String?> lanLocalAddress() => _no();
  @override
  Future<Duration?> ping() => _no();
  @override
  Future<void> setHideSensitiveApps(bool hide) => _no();
  @override
  Future<List<NetworkAdapter>> networkAdapters() => _no();
  @override
  Stream<List<LanEndpoint>> get lanEndpoints => const Stream.empty();

  // D3: phones, pairing & BLE
  @override
  Future<PhoneRoster> phoneRoster() => _no();
  @override
  Stream<PhoneRoster> get phones => const Stream.empty();
  @override
  Future<void> setActivePhone(String phoneId) => _no();
  @override
  Future<void> renamePhone(String phoneId, String label) => _no();
  @override
  Future<void> forgetPhone(String phoneId) => _no();
  @override
  Stream<PairingSession> get pairing => const Stream.empty();
  @override
  Future<PairingSession> startCodePairing() => _no();
  @override
  Future<PairingSession> submitPairingCode(String sessionId, String code) => _no();
  @override
  Future<PairingLinkInfo> readPairingLink(String link) => _no();
  @override
  Future<PairingSession> startQrPairing() => _no();
  @override
  Future<PairingSession> confirmPairing(String sessionId) => _no();
  @override
  Future<void> cancelPairing(String sessionId) => _no();
  @override
  Stream<UsbPairOffer> get usbPairOffers => const Stream.empty();
  @override
  Future<PairingSession> startUsbPairing(String offerId) => _no();
  @override
  Future<void> acceptUsbPair(String offerId) => _no();
  @override
  Future<void> declineUsbPair(String offerId) => _no();
  @override
  Future<BleStatus> bleStatus() => _no();
  @override
  Stream<BleStatus> get ble => const Stream.empty();
  @override
  Future<void> startBleFind() => _no();
  @override
  Future<void> stopBleFind() => _no();

  // D4: alerts & calls
  @override
  Future<AlertSnapshot> alertSnapshot() => _no();
  @override
  Stream<AlertSnapshot> get alerts => const Stream.empty();
  @override
  Future<void> dismissAlert(String id) => _no();
  @override
  Future<void> dismissAllAlerts() => _no();
  @override
  Future<void> sendTestAlert() => _no();
  @override
  Future<void> copyAlertOtp(String alertId) => _no();
  @override
  Future<CallState> callSnapshot() => _no();
  @override
  Stream<CallState> get call => const Stream.empty();
  @override
  Future<void> answerCall() => _no();
  @override
  Future<void> declineCall() => _no();

  // D5: overlay host (native, non-activating; the fake records presentations)
  @override
  Future<void> showOverlay(OverlaySpec spec) => _no();
  @override
  Future<void> updateOverlay(OverlaySpec spec) => _no();
  @override
  Future<void> dismissOverlay(String overlayId) => _no();
  @override
  Future<void> dismissAllOverlays() => _no();
  @override
  Stream<OverlayAction> get overlayActions => const Stream.empty();

  // D6: clipboard & send-to-phone text
  @override
  Future<ClipboardStatus> clipboardStatus() => _no();
  @override
  Stream<ClipboardStatus> get clipboard => const Stream.empty();
  @override
  Future<void> setClipboardSync(bool enabled) => _no();
  @override
  Future<void> copyClipboardToPhone() => _no();
  @override
  Future<void> sendTextToPhone(String text) => _no();

  // D7: telemetry & media
  @override
  Future<Telemetry> telemetrySnapshot() => _no();
  @override
  Stream<Telemetry> get telemetry => const Stream.empty();
  @override
  Future<NowPlaying> nowPlayingSnapshot() => _no();
  @override
  Stream<NowPlaying> get nowPlaying => const Stream.empty();
  @override
  Future<void> playerAction(PlayerAction action, {Duration? position}) => _no();

  // D8: files & transfers (remote paths are POSIX, under /sdcard; the core owns the jail)
  @override
  Future<List<VfsRoot>> vfsRoots() => _no();
  @override
  Future<List<VfsEntry>> listDirectory(String path) => _no();
  @override
  Future<List<VfsEntry>> searchFiles(String query, {String? underPath, int? limit}) => _no();
  @override
  Future<VfsStat> statFile(String path) => _no();
  @override
  Future<Uint8List?> thumbnail(String path, {int maxEdge = 256}) => _no();
  @override
  Future<String> enqueueDownload(String remotePath, String localPath) => _no();
  @override
  Future<String> enqueueUpload(String localPath, String remotePath) => _no();
  @override
  Future<List<TransferInfo>> transferHistory() => _no();
  @override
  Stream<List<TransferInfo>> get transfers => const Stream.empty();
  @override
  Future<void> cancelTransfer(String transferId) => _no();
  @override
  Future<void> clearTransferHistory() => _no();
  @override
  Future<void> createDirectory(String path) => _no();
  @override
  Future<void> renamePath(String from, String to) => _no();
  @override
  Future<void> deletePath(String path, {bool recursive = false}) => _no();

  // D9: apps (package names validated with isValidPackageName)
  @override
  Future<List<AppEntry>> listApps({bool refresh = false}) => _no();
  @override
  Stream<List<AppEntry>> get apps => const Stream.empty();
  @override
  Future<Uint8List?> appIcon(String packageName) => _no();
  @override
  Future<AppDetails> appDetails(String packageName) => _no();
  @override
  Future<void> launchApp(String packageName) => _no();
  @override
  Future<void> stopApp(String packageName) => _no();
  @override
  Future<void> uninstallApp(String packageName) => _no();
  @override
  Future<void> installApk(String localPath) => _no();
  @override
  Stream<AppOperation> get appOperations => const Stream.empty();

  // D10: handoff & share
  @override
  Stream<HandoffRequest> get incomingHandoff => const Stream.empty();
  @override
  Future<void> respondToHandoff(String id, HandoffDecision decision) => _no();
  @override
  Stream<IncomingShare> get incomingShares => const Stream.empty();
  @override
  Future<void> respondToShare(String id, ShareDecision decision) => _no();
  @override
  Future<void> sendUriToPhone(Uri uri) => _no();

  // D11: mirror, camera, scrcpy & wireless
  @override
  Future<ScrcpyStatus> scrcpyStatus() => _no();
  @override
  Future<MirrorState> mirrorSnapshot() => _no();
  @override
  Stream<MirrorState> get mirror => const Stream.empty();
  @override
  Future<MirrorState> startMirror(MirrorRequest request) => _no();
  @override
  Future<void> stopMirror() => _no();
  @override
  Future<MirrorState> cameraSnapshot() => _no();
  @override
  Stream<MirrorState> get camera => const Stream.empty();
  @override
  Future<MirrorState> startCamera(MirrorRequest request) => _no();
  @override
  Future<void> stopCamera() => _no();
  @override
  Future<List<CameraOption>> cameraOptions(String phoneId) => _no();
  @override
  Future<String?> stopRecording(String sessionId) => _no();
  @override
  Future<AdbBridgeInfo> adbBridgeInfo() => _no();
  @override
  Future<void> setAdbBridgeEnabled(bool enabled) => _no();
  @override
  Stream<WirelessScrcpyStatus> get wirelessScrcpy => const Stream.empty();
  @override
  Future<WirelessScrcpyStatus> wirelessScrcpyStatus() => _no();
  @override
  Future<void> armWirelessAdb() => _no();

  // D12: PC Mode, app windows, levels, Remote PC
  @override
  Future<PcModeState> pcModeSnapshot() => _no();
  @override
  Stream<PcModeState> get pcMode => const Stream.empty();
  @override
  Future<PcModeState> startPcMode(PcModeRequest request) => _no();
  @override
  Future<void> stopPcMode() => _no();
  @override
  Stream<List<AppWindowInfo>> get appWindows => const Stream.empty();
  @override
  Future<List<AppWindowInfo>> appWindowsSnapshot() => _no();
  @override
  Future<void> openAppWindow(String packageName) => _no();
  @override
  Future<void> closeAppWindow(String windowId) => _no();
  @override
  Future<void> focusAppWindow(String windowId) => _no();
  @override
  Future<DeviceLevels> deviceLevelsSnapshot() => _no();
  @override
  Stream<DeviceLevels> get deviceLevels => const Stream.empty();
  @override
  Future<void> setMediaVolume(int level) => _no();
  @override
  Future<void> setBrightness(int level) => _no();
  @override
  Future<RemotePcState> remotePcSnapshot() => _no();
  @override
  Stream<RemotePcState> get remotePc => const Stream.empty();
  @override
  Future<void> startRemotePc(RemotePcRequest request) => _no();
  @override
  Future<void> stopRemotePc() => _no();

  // D13: surfaces & live input (only with an active, user-visible session)
  @override
  Future<List<SurfaceInfo>> listSurfaces() => _no();
  @override
  Stream<List<SurfaceInfo>> get surfaces => const Stream.empty();
  @override
  Stream<SurfaceFrame> get surfaceFrames => const Stream.empty();
  @override
  Future<void> sendTouch(TouchInput input) => _no();
  @override
  Future<void> sendScroll(ScrollInput input) => _no();
  @override
  Future<void> sendKey(KeyInput input) => _no();
  @override
  Future<void> sendText(String surfaceId, String text) => _no();
  @override
  Future<void> sendEdit(EditInput input) => _no();

  // D14: host shell, dialogs, power, focus, settings, diagnostics
  @override
  Stream<ShellEvent> get shellEvents => const Stream.empty();
  @override
  Future<void> configureShell(ShellConfig config) => _no();
  @override
  Future<ShellInfo> shellInfo() => _no();
  @override
  Future<String?> pickFile(FileDialogRequest request) => _no();
  @override
  Future<List<String>> pickFiles(FileDialogRequest request) => _no();
  @override
  Future<String?> pickFolder(FileDialogRequest request) => _no();
  @override
  Future<String?> pickSaveFile(FileDialogRequest request) => _no();
  @override
  Future<PowerState> powerSnapshot() => _no();
  @override
  Stream<PowerState> get power => const Stream.empty();
  @override
  Future<FocusState> focusSnapshot() => _no();
  @override
  Stream<FocusState> get focus => const Stream.empty();
  @override
  Future<AppSettings> getSettings() => _no();
  @override
  Stream<AppSettings> get settingsStream => const Stream.empty();
  @override
  Future<AppSettings> updateSettings(SettingsPatch patch) => _no();
  @override
  Future<void> resetSettings() => _no();
  @override
  Stream<Problem> get problems => const Stream.empty();
  @override
  Future<DiagnosticsReport> runDiagnostics() => _no();
  @override
  Future<String> diagnosticsText() => _no();
  @override
  Future<void> openExternalUri(Uri uri) => _no();

  // D15: Windows-exclusive (P3), reserved. Each is activated by an X1 entry when its feature starts; until
  @override
  Future<VaultStatus> vaultStatus() => _no();
  @override
  Future<bool> verifyHello(String reason) => _no();
  @override
  Future<void> setVaultLockEnabled(bool enabled) => _no();
  @override
  Future<ProximityLockState> proximityLockState() => _no();
  @override
  Future<void> setProximityLockEnabled(bool enabled) => _no();
  @override
  Future<ShellIntegrationStatus> shellIntegrationStatus() => _no();
  @override
  Future<List<ShellIntegrationStatus>> shellIntegrations() => _no();
  @override
  Future<void> setShellIntegrationEnabled(ShellIntegrationKind kind, bool enabled) => _no();
  @override
  Stream<IncomingShellFiles> get incomingShellFiles => const Stream.empty();
  @override
  Future<void> respondToIncomingShellFiles(String id, bool accept) => _no();
  @override
  Future<CloudFilesStatus> cloudFilesStatus() => _no();
  @override
  Future<void> setCloudFilesMountEnabled(bool enabled) => _no();
  @override
  Future<void> setVirtualCameraActive(bool active) => _no();
  @override
  Future<void> requestGenericSystemToast(GenericToastKind kind) => _no();
}
