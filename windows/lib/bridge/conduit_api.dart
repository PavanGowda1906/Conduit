// Bridge Contract v1: the only interface between the Flutter app (Track B) and the platform (Track A).
//
// Shared, add-only (Master Plan §9.7, prompt X1). Implemented by FakeConduitApi (demo + tests) and
// RustConduitApi (flutter_rust_bridge over conduit-ffi + conduit_host). UI code depends on this file and
// models.dart only, never on generated Rust bindings (test/bridge/boundary_test.dart enforces it).
//
// Conventions (§9.3): every fallible call throws ConduitFailure; live domains have a snapshot getter and a
// broadcast stream (subscribe first, then read the snapshot, then keep the newer `sequence`); telemetry,
// transfer progress and session snapshots are coalesced to at most 10 Hz; alerts, calls and pairing are
// never dropped. Members that return phone content hand it to the UI process only and never log it.

import 'dart:async';
import 'dart:typed_data';

import 'models.dart';

export 'models.dart';

const int conduitApiVersion = 1;

abstract interface class ConduitApi {
  // D1: lifecycle & capabilities ------------------------------------------------------------------------

  /// Creates the platform (single-instance check, prefs, creds, native hosts). Fast (< 250 ms), never
  /// connects the tunnel. A no-op for the fake. Called once before any other member.
  Future<HostCapabilities> initialize();

  /// Stops native hosts, closes streams, releases resources. Idempotent.
  Future<void> dispose();

  /// App, build and platform versions (no secrets).
  Future<AppInfo> appInfo();

  /// Same value [initialize] returned; callable any time after it.
  Future<HostCapabilities> capabilities();

  // D2: session & transport -----------------------------------------------------------------------------

  Future<SessionSnapshot> sessionSnapshot();
  Stream<SessionSnapshot> get session;
  Stream<UsbPresence> get usbPresence;
  Future<void> connect();
  Future<void> disconnect();
  Future<void> probeNow();
  Future<void> setRouteHold(bool hold);
  Future<void> setTransportMode(TransportMode mode);
  Future<void> setLanEndpoints(List<LanEndpoint> endpoints);
  Future<void> setCableInterface(int? interfaceIndex);
  Future<void> redialWhenIdle();
  Future<String?> lanLocalAddress();
  Future<Duration?> ping();
  Future<void> setHideSensitiveApps(bool hide);
  Future<List<NetworkAdapter>> networkAdapters();

  /// Discovered endpoints; the newest list wins.
  Stream<List<LanEndpoint>> get lanEndpoints;

  // D3: phones, pairing & BLE ---------------------------------------------------------------------------

  Future<PhoneRoster> phoneRoster();
  Stream<PhoneRoster> get phones;

  /// Switching mid-session disconnects the old phone, then connects the new one.
  Future<void> setActivePhone(String phoneId);
  Future<void> renamePhone(String phoneId, String label);

  /// Deletes the phone's credential. Irreversible: the UI confirms first.
  Future<void> forgetPhone(String phoneId);

  Stream<PairingSession> get pairing;

  /// Every way of pairing stops at [PairingStage.confirmSas]: until [confirmPairing] nothing is saved on this PC
  /// and nothing connects. Cancelling, closing, or two minutes without an answer wipe the new key.
  Future<PairingSession> startCodePairing();

  /// [code] is the whole `conduit://pair?…` link the phone's "Pair with a code" gives (X1 2027-01-02; it never
  /// was 6 digits). Check it with [readPairingLink] and ask the user first: the phone replaces the computer it
  /// was paired with as soon as this runs. invalidArgument leaves the session open for another try.
  Future<PairingSession> submitPairingCode(String sessionId, String code);

  /// What a pasted link points at, to ask "Pair with this phone?". Contacts nobody. X1 2027-01-02.
  Future<PairingLinkInfo> readPairingLink(String link);

  /// Anyone's scan of the QR code pairs, and the phone replaces its old computer then: warn before calling.
  Future<PairingSession> startQrPairing();

  /// The user compared the security codes and clicked "Codes match": the only call that saves a pairing and
  /// connects. Works once. X1 2027-01-02.
  Future<PairingSession> confirmPairing(String sessionId);
  Future<void> cancelPairing(String sessionId);

  /// A phone with Conduit was plugged in while none is paired. Nothing was exchanged with it yet.
  Stream<UsbPairOffer> get usbPairOffers;

  /// The user read the warning and wants to go on: pairs over the cable up to [PairingStage.confirmSas]. Phone
  /// and PC both hold the result until [confirmPairing] or [cancelPairing]. X1 2027-01-02.
  Future<PairingSession> startUsbPairing(String offerId);

  /// Replaced by [startUsbPairing] + [confirmPairing] (X1 2027-01-02); always throws notSupported, because it
  /// has no place to compare the codes.
  Future<void> acceptUsbPair(String offerId);
  Future<void> declineUsbPair(String offerId);

  Future<BleStatus> bleStatus();
  Stream<BleStatus> get ble;
  Future<void> startBleFind();
  Future<void> stopBleFind();

  // D4: alerts & calls ----------------------------------------------------------------------------------

  Future<AlertSnapshot> alertSnapshot();
  Stream<AlertSnapshot> get alerts;
  Future<void> dismissAlert(String id);
  Future<void> dismissAllAlerts();
  Future<void> sendTestAlert();

  /// Copies the one-time code of alert [alertId] to this PC's clipboard with the Windows exclusion formats set
  /// (never in clipboard history, cloud clipboard or clipboard monitors) and clears it again after 45 s if it is
  /// still ours. The host copies the code it already holds; the UI never passes the code back down.
  /// X1 2026-12-31 (B3). notFound when the alert has no code; notSupported until the host implements it.
  Future<void> copyAlertOtp(String alertId);

  Future<CallState> callSnapshot();
  Stream<CallState> get call;
  Future<void> answerCall();
  Future<void> declineCall();

  // D5: overlay host (native, non-activating; the fake records presentations) -------------------------------

  Future<void> showOverlay(OverlaySpec spec);
  Future<void> updateOverlay(OverlaySpec spec);
  Future<void> dismissOverlay(String overlayId);
  Future<void> dismissAllOverlays();
  Stream<OverlayAction> get overlayActions;

  // D6: clipboard & send-to-phone text ------------------------------------------------------------------

  Future<ClipboardStatus> clipboardStatus();
  Stream<ClipboardStatus> get clipboard;
  Future<void> setClipboardSync(bool enabled);
  Future<void> copyClipboardToPhone();
  Future<void> sendTextToPhone(String text);

  // D7: telemetry & media -------------------------------------------------------------------------------

  Future<Telemetry> telemetrySnapshot();
  Stream<Telemetry> get telemetry;
  Future<NowPlaying> nowPlayingSnapshot();
  Stream<NowPlaying> get nowPlaying;

  /// [position] is used by [PlayerAction.seek] only.
  Future<void> playerAction(PlayerAction action, {Duration? position});

  // D8: files & transfers (remote paths are POSIX, under /sdcard; the core owns the jail) ------------------

  Future<List<VfsRoot>> vfsRoots();
  Future<List<VfsEntry>> listDirectory(String path);
  Future<List<VfsEntry>> searchFiles(String query, {String? underPath, int? limit});
  Future<VfsStat> statFile(String path);
  Future<Uint8List?> thumbnail(String path, {int maxEdge = 256});

  /// Returns the transfer id. [localPath] is a full Windows path the user picked.
  Future<String> enqueueDownload(String remotePath, String localPath);
  Future<String> enqueueUpload(String localPath, String remotePath);
  Future<List<TransferInfo>> transferHistory();
  Stream<List<TransferInfo>> get transfers;
  Future<void> cancelTransfer(String transferId);
  Future<void> clearTransferHistory();
  Future<void> createDirectory(String path);
  Future<void> renamePath(String from, String to);

  /// Refuses /, /sdcard, /storage and /storage/emulated/0 with [FailureCode.permissionDenied].
  Future<void> deletePath(String path, {bool recursive = false});

  // D9: apps (package names validated with isValidPackageName) -------------------------------------------

  Future<List<AppEntry>> listApps({bool refresh = false});
  Stream<List<AppEntry>> get apps;
  Future<Uint8List?> appIcon(String packageName);

  /// §9.6 names this `appInfo(String packageName)`, which collides with D1 `appInfo()` (Dart has no
  /// overloading). Named after its return type; see the BRIDGE-CONTRACT changelog.
  Future<AppDetails> appDetails(String packageName);
  Future<void> launchApp(String packageName);
  Future<void> stopApp(String packageName);
  Future<void> uninstallApp(String packageName);
  Future<void> installApk(String localPath);
  Stream<AppOperation> get appOperations;

  // D10: handoff & share --------------------------------------------------------------------------------

  /// Nothing is opened on the PC before the user accepts.
  Stream<HandoffRequest> get incomingHandoff;
  Future<void> respondToHandoff(String id, HandoffDecision decision);
  Stream<IncomingShare> get incomingShares;
  Future<void> respondToShare(String id, ShareDecision decision);
  Future<void> sendUriToPhone(Uri uri);

  // D11: mirror, camera, scrcpy & wireless --------------------------------------------------------------

  Future<ScrcpyStatus> scrcpyStatus();
  Future<MirrorState> mirrorSnapshot();
  Stream<MirrorState> get mirror;
  Future<MirrorState> startMirror(MirrorRequest request);
  Future<void> stopMirror();

  Future<MirrorState> cameraSnapshot();
  Stream<MirrorState> get camera;
  Future<MirrorState> startCamera(MirrorRequest request);
  Future<void> stopCamera();
  Future<List<CameraOption>> cameraOptions(String phoneId);

  /// Recording starts with the session (MirrorRequest.record == true) because scrcpy records from launch.
  /// This finalises the file gracefully (scrcpy is closed with WM_CLOSE so the MP4 plays) and, for camera
  /// recording, ends the session. Returns the saved local path, or null when there was nothing to finalise.
  Future<String?> stopRecording(String sessionId);

  /// The encrypted ADB bridge; its local proxy binds 127.0.0.1 only.
  Future<AdbBridgeInfo> adbBridgeInfo();
  Future<void> setAdbBridgeEnabled(bool enabled);

  Stream<WirelessScrcpyStatus> get wirelessScrcpy;

  /// Current wireless scrcpy state (X1 2026-12-31: the stream had no snapshot).
  Future<WirelessScrcpyStatus> wirelessScrcpyStatus();

  /// Arms adbd on the shared port 5555 through the encrypted bridge (never `adb connect <ip>:5555`).
  Future<void> armWirelessAdb();

  // D12: PC Mode, app windows, levels, Remote PC --------------------------------------------------------

  Future<PcModeState> pcModeSnapshot();
  Stream<PcModeState> get pcMode;
  Future<PcModeState> startPcMode(PcModeRequest request);
  Future<void> stopPcMode();

  Stream<List<AppWindowInfo>> get appWindows;

  /// Current app windows (X1 2026-12-31: the stream had no snapshot).
  Future<List<AppWindowInfo>> appWindowsSnapshot();
  Future<void> openAppWindow(String packageName);
  Future<void> closeAppWindow(String windowId);
  Future<void> focusAppWindow(String windowId);

  Future<DeviceLevels> deviceLevelsSnapshot();
  Stream<DeviceLevels> get deviceLevels;
  Future<void> setMediaVolume(int level);
  Future<void> setBrightness(int level);

  /// Remote PC: explicit consent every session, a visible indicator, one-click stop.
  Future<RemotePcState> remotePcSnapshot();
  Stream<RemotePcState> get remotePc;
  Future<void> startRemotePc(RemotePcRequest request);
  Future<void> stopRemotePc();

  // D13: surfaces & live input (only with an active, user-visible session) --------------------------------

  Future<List<SurfaceInfo>> listSurfaces();
  Stream<List<SurfaceInfo>> get surfaces;
  Stream<SurfaceFrame> get surfaceFrames;
  Future<void> sendTouch(TouchInput input);
  Future<void> sendScroll(ScrollInput input);
  Future<void> sendKey(KeyInput input);
  Future<void> sendText(String surfaceId, String text);
  Future<void> sendEdit(EditInput input);

  // D14: host shell, dialogs, power, focus, settings, diagnostics ------------------------------------------

  Stream<ShellEvent> get shellEvents;
  Future<void> configureShell(ShellConfig config);
  Future<ShellInfo> shellInfo();
  Future<String?> pickFile(FileDialogRequest request);
  Future<List<String>> pickFiles(FileDialogRequest request);
  Future<String?> pickFolder(FileDialogRequest request);
  Future<String?> pickSaveFile(FileDialogRequest request);

  Future<PowerState> powerSnapshot();
  Stream<PowerState> get power;
  Future<FocusState> focusSnapshot();
  Stream<FocusState> get focus;

  Future<AppSettings> getSettings();
  Stream<AppSettings> get settingsStream;

  /// Applies [patch] and returns the full new settings.
  Future<AppSettings> updateSettings(SettingsPatch patch);
  Future<void> resetSettings();

  Stream<Problem> get problems;
  Future<DiagnosticsReport> runDiagnostics();

  /// Sanitized text for "Copy diagnostics": no serials, content, tokens or per-user paths.
  Future<String> diagnosticsText();

  /// Only from an explicit user action; opens the default browser. Accepts http and https only.
  Future<void> openExternalUri(Uri uri);

  // D15: Windows-exclusive (P3), reserved. Each is activated by an X1 entry when its feature starts; until
  // then the fake reports capability false / notSupported and Rust throws notSupported. ----------------

  // W-P3-04 Hello vault
  Future<VaultStatus> vaultStatus();
  Future<bool> verifyHello(String reason);
  Future<void> setVaultLockEnabled(bool enabled);

  // W-P3-18 BLE proximity lock
  Future<ProximityLockState> proximityLockState();
  Future<void> setProximityLockEnabled(bool enabled);

  // W-P3-01/02/10 shell integration (Send to phone, Share target, jump lists)
  Future<ShellIntegrationStatus> shellIntegrationStatus();

  /// Every kind (X1 2027-01-02); [shellIntegrationStatus] answers for sendToPhone only.
  Future<List<ShellIntegrationStatus>> shellIntegrations();
  Future<void> setShellIntegrationEnabled(ShellIntegrationKind kind, bool enabled);
  Stream<IncomingShellFiles> get incomingShellFiles;
  Future<void> respondToIncomingShellFiles(String id, bool accept);

  // W-P3-03 Cloud Files phone drive
  Future<CloudFilesStatus> cloudFilesStatus();
  Future<void> setCloudFilesMountEnabled(bool enabled);

  // W-P3-06 virtual webcam
  Future<void> setVirtualCameraActive(bool active);

  // W-P3-14 generic system toasts: an enum only, never content
  Future<void> requestGenericSystemToast(GenericToastKind kind);
}
