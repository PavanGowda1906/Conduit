// Bridge Contract v1: the shared value models (Master Plan §9.5 and the §9.6 addenda).
//
// Shared, add-only (plan §9.7). Plain immutable Dart: no Flutter, no codegen. Every model has value
// equality over its fields. toString() never prints fields, so phone content (alert text, clipboard,
// file names, pairing codes) cannot reach a log through string interpolation.

import 'dart:typed_data';

/// JSON-safe maps, lists and primitives (diagnostics, `conduit-cli status --json`).
typedef JsonValue = Object?;

/// Opaque phone id. Never a secret, never a serial.
typedef PhoneId = String;

// ---------------------------------------------------------------------------------------------------
// Value equality without codegen.

bool _deepEq(Object? a, Object? b) {
  if (identical(a, b)) return true;
  if (a is List && b is List) {
    if (a.length != b.length) return false;
    for (var i = 0; i < a.length; i++) {
      if (!_deepEq(a[i], b[i])) return false;
    }
    return true;
  }
  if (a is Set && b is Set) return a.length == b.length && a.containsAll(b);
  if (a is Map && b is Map) {
    if (a.length != b.length) return false;
    for (final k in a.keys) {
      if (!b.containsKey(k) || !_deepEq(a[k], b[k])) return false;
    }
    return true;
  }
  return a == b;
}

int _deepHash(Object? o) {
  if (o is List) return Object.hashAll(o.map(_deepHash));
  if (o is Set) return Object.hashAllUnordered(o.map(_deepHash));
  if (o is Map) return Object.hashAllUnordered(o.entries.map((e) => Object.hash(_deepHash(e.key), _deepHash(e.value))));
  return o.hashCode;
}

/// Base for contract models: equality and hashCode over [props]; a toString that names the type only.
abstract class ContractValue {
  const ContractValue();

  List<Object?> get props;

  @override
  bool operator ==(Object other) => identical(this, other) || (other.runtimeType == runtimeType && _deepEq(props, (other as ContractValue).props));

  @override
  int get hashCode => Object.hash(runtimeType, _deepHash(props));

  @override
  String toString() => '$runtimeType(…)';
}

// ---------------------------------------------------------------------------------------------------
// Failures (§9.3)

enum FailureCode {
  notPaired,
  phoneOffline,
  phoneBusy,
  pairingFailed,
  pairingTimeout,
  adbNotFound,
  adbUnauthorized,
  permissionDenied,
  notFound,
  invalidArgument,
  conflict,
  timeout,
  cancelled,
  unsupported,
  hostUnavailable,
  notSupported,
  internal,

  /// Works only while the phone is on the USB cable (X1 2027-01-02).
  usbRequired,

  /// Not enough free space, on the phone or on this PC (X1 2027-01-02).
  storageFull,

  /// The connection fails without a reason, as with a phone that was unpaired there: it only hangs up (X1 2027-01-02).
  connectionFailed,
}

/// The only error type that crosses the bridge. [message] is short, safe user-facing English; [detail] is
/// sanitized technical context ("adb exit 1"), never content, secrets or full user paths.
class ConduitFailure implements Exception {
  const ConduitFailure(this.code, this.message, {this.detail});

  const ConduitFailure.notPaired() : this(FailureCode.notPaired, 'No phone is paired.');
  const ConduitFailure.phoneOffline() : this(FailureCode.phoneOffline, 'The phone is not connected.');
  const ConduitFailure.cancelled() : this(FailureCode.cancelled, 'Cancelled.');
  const ConduitFailure.notSupported() : this(FailureCode.notSupported, 'Not available on this PC or build.');
  const ConduitFailure.invalidArgument() : this(FailureCode.invalidArgument, 'That value is not valid.');
  const ConduitFailure.notFound() : this(FailureCode.notFound, 'Not found.');
  const ConduitFailure.internal() : this(FailureCode.internal, 'Something went wrong.');

  final FailureCode code;
  final String message;
  final String? detail;

  @override
  bool operator ==(Object other) => other is ConduitFailure && other.code == code && other.message == message && other.detail == detail;

  @override
  int get hashCode => Object.hash(code, message, detail);

  /// Code and the safe message only; [detail] stays out of logs.
  @override
  String toString() => 'ConduitFailure(${code.name}): $message';
}

// ---------------------------------------------------------------------------------------------------
// Lifecycle & capabilities (D1)

enum SupportLevel { primary, bestEffort }

class HostCapabilities extends ContractValue {
  const HostCapabilities({
    this.platform = 'windows',
    required this.windowsMajor,
    required this.windowsBuild,
    required this.isWindows11,
    this.windowsHelloAvailable = false,
    this.cloudFilesAvailable = false,
    this.virtualCameraSupported = false,
    this.mediaFoundationAvailable = false,
    this.nativeMirrorAvailable = false,
    this.bleAvailable = false,
    this.bleAdapterName,
    this.systemToastAvailable = false,
    this.smtcAvailable = false,
    this.remotePcAudioAvailable = false,
    this.msixPackaged = false,
    this.supportLevel = SupportLevel.primary,
  });

  final String platform;
  final int windowsMajor;
  final int windowsBuild;
  final bool isWindows11;
  final bool windowsHelloAvailable;
  final bool cloudFilesAvailable;
  final bool virtualCameraSupported;
  final bool mediaFoundationAvailable;
  final bool nativeMirrorAvailable;
  final bool bleAvailable;
  final String? bleAdapterName;
  final bool systemToastAvailable;

  /// Windows' media controls (volume flyout, media keys) can show what the phone plays (A4, add-only).
  final bool smtcAvailable;

  /// Remote PC can send this PC's sound (A7, add-only). The phone's app has no way to take it yet.
  final bool remotePcAudioAvailable;
  final bool msixPackaged;
  final SupportLevel supportLevel;

  @override
  List<Object?> get props => [
        platform, windowsMajor, windowsBuild, isWindows11, windowsHelloAvailable, cloudFilesAvailable, //
        virtualCameraSupported, mediaFoundationAvailable, nativeMirrorAvailable, bleAvailable, bleAdapterName,
        systemToastAvailable, smtcAvailable, remotePcAudioAvailable, msixPackaged, supportLevel,
      ];
}

class AppInfo extends ContractValue {
  const AppInfo({required this.appVersion, required this.buildNumber, required this.conduitApiVersion, this.coreVersion, this.scrcpyVersion});

  final String appVersion;
  final int buildNumber;
  final int conduitApiVersion;
  final String? coreVersion;
  final String? scrcpyVersion;

  @override
  List<Object?> get props => [appVersion, buildNumber, conduitApiVersion, coreVersion, scrcpyVersion];
}

// ---------------------------------------------------------------------------------------------------
// Session & transport (D2)

enum TransportMode { auto, usbOnly, wifiOnly }

enum ConnectionRoute { disconnected, searching, usb, wifiDirect, wifiLan, wifiUpstream, wifiBle, error }

enum SessionPhase { idle, connecting, connected, backoff, hold }

/// Core `SessionSnapshot` / `session_epoch`, mapped 1:1.
class SessionSnapshot extends ContractValue {
  const SessionSnapshot({
    required this.sequence,
    required this.epoch,
    this.phoneId,
    required this.route,
    required this.phase,
    required this.since,
    this.lastError,
    required this.usbPresent,
    required this.wirelessMode,
    this.lanLocalAddress,
  });

  final int sequence;
  final int epoch;
  final PhoneId? phoneId;
  final ConnectionRoute route;
  final SessionPhase phase;
  final DateTime since;
  final FailureCode? lastError;
  final bool usbPresent;
  final bool wirelessMode;
  final String? lanLocalAddress;

  bool get isOnline => phase == SessionPhase.connected;

  SessionSnapshot copyWith({
    int? sequence,
    int? epoch,
    PhoneId? phoneId,
    ConnectionRoute? route,
    SessionPhase? phase,
    DateTime? since,
    FailureCode? lastError,
    bool clearLastError = false,
    bool? usbPresent,
    bool? wirelessMode,
    String? lanLocalAddress,
  }) =>
      SessionSnapshot(
        sequence: sequence ?? this.sequence,
        epoch: epoch ?? this.epoch,
        phoneId: phoneId ?? this.phoneId,
        route: route ?? this.route,
        phase: phase ?? this.phase,
        since: since ?? this.since,
        lastError: clearLastError ? null : (lastError ?? this.lastError),
        usbPresent: usbPresent ?? this.usbPresent,
        wirelessMode: wirelessMode ?? this.wirelessMode,
        lanLocalAddress: lanLocalAddress ?? this.lanLocalAddress,
      );

  @override
  List<Object?> get props => [sequence, epoch, phoneId, route, phase, since, lastError, usbPresent, wirelessMode, lanLocalAddress];
}

/// USB state of the paired phone. [serial] is set only for a phone that passes the paired-phone rules and is
/// for UI hints only: never displayed, never logged.
class UsbPresence extends ContractValue {
  const UsbPresence({required this.attached, this.serial, required this.companionPresent, required this.changedAt});

  final bool attached;
  final String? serial;
  final bool companionPresent;
  final DateTime changedAt;

  @override
  List<Object?> get props => [attached, serial, companionPresent, changedAt];
}

enum LanSource { mdns, sysLan, gateway, ble, manual }

class LanEndpoint extends ContractValue {
  const LanEndpoint({required this.host, required this.port, required this.source});

  final String host;
  final int port;
  final LanSource source;

  @override
  List<Object?> get props => [host, port, source];
}

class NetworkAdapter extends ContractValue {
  const NetworkAdapter({
    required this.index,
    required this.name,
    required this.description,
    required this.isWired,
    required this.isUp,
    this.addresses = const [],
    this.gateway,
  });

  final int index;
  final String name;
  final String description;
  final bool isWired;
  final bool isUp;

  /// LAN addresses only (RFC 1918, link-local, ULA).
  final List<String> addresses;
  final String? gateway;

  @override
  List<Object?> get props => [index, name, description, isWired, isUp, addresses, gateway];
}

// ---------------------------------------------------------------------------------------------------
// Phones, pairing & BLE (D3)

class PairedPhone extends ContractValue {
  const PairedPhone({required this.id, required this.label, this.model, this.androidVersion, this.lastSeen, required this.isActive, this.wirelessEnabled});

  final PhoneId id;
  final String label;
  final String? model;
  final String? androidVersion;
  final DateTime? lastSeen;
  final bool isActive;
  final bool? wirelessEnabled;

  PairedPhone copyWith({String? label, DateTime? lastSeen, bool? isActive, bool? wirelessEnabled}) => PairedPhone(
        id: id,
        label: label ?? this.label,
        model: model,
        androidVersion: androidVersion,
        lastSeen: lastSeen ?? this.lastSeen,
        isActive: isActive ?? this.isActive,
        wirelessEnabled: wirelessEnabled ?? this.wirelessEnabled,
      );

  @override
  List<Object?> get props => [id, label, model, androidVersion, lastSeen, isActive, wirelessEnabled];
}

class PhoneRoster extends ContractValue {
  const PhoneRoster({this.phones = const [], this.activePhoneId, required this.sequence});

  final List<PairedPhone> phones;
  final PhoneId? activePhoneId;
  final int sequence;

  PairedPhone? get active {
    for (final p in phones) {
      if (p.id == activePhoneId) return p;
    }
    return null;
  }

  @override
  List<Object?> get props => [phones, activePhoneId, sequence];
}

enum PairingMethod { code, qr, usbZeroClick }

enum PairingStage { starting, awaitingPhone, awaitingCode, confirmSas, paired, failed, cancelled, expired }

/// One pairing attempt. [sas] and [code] are transient: shown or typed in the UI, never persisted or logged.
class PairingSession extends ContractValue {
  const PairingSession({
    required this.id,
    required this.method,
    required this.stage,
    this.sas,
    this.code,
    this.qrPayload,
    this.qrPng,
    this.expiresAt,
    this.phoneLabel,
    this.failure,
  });

  final String id;
  final PairingMethod method;
  final PairingStage stage;
  final String? sas;
  final String? code;
  final String? qrPayload;
  final Uint8List? qrPng;
  final DateTime? expiresAt;
  final String? phoneLabel;
  final FailureCode? failure;

  bool get isFinished => stage == PairingStage.paired || stage == PairingStage.failed || stage == PairingStage.cancelled || stage == PairingStage.expired;

  PairingSession copyWith({PairingStage? stage, String? sas, String? code, String? phoneLabel, FailureCode? failure}) => PairingSession(
        id: id,
        method: method,
        stage: stage ?? this.stage,
        sas: sas ?? this.sas,
        code: code ?? this.code,
        qrPayload: qrPayload,
        qrPng: qrPng,
        expiresAt: expiresAt,
        phoneLabel: phoneLabel ?? this.phoneLabel,
        failure: failure ?? this.failure,
      );

  @override
  List<Object?> get props => [id, method, stage, sas, code, qrPayload, qrPng, expiresAt, phoneLabel, failure];
}

/// What a pasted pairing link points at. The link itself (a secret) stays with the caller. X1 2027-01-02.
class PairingLinkInfo extends ContractValue {
  const PairingLinkInfo({required this.phoneLabel, required this.overUsb});

  /// The name in the link: what the phone says, not proof of which phone it is.
  final String phoneLabel;

  /// The link works through the USB cable only.
  final bool overUsb;

  @override
  List<Object?> get props => [phoneLabel, overUsb];
}

/// USB pairing offer; never auto-accepted. [sas] is empty: the codes exist only after `startUsbPairing`.
class UsbPairOffer extends ContractValue {
  const UsbPairOffer({required this.offerId, this.deviceLabel, required this.sas, required this.expiresAt});

  final String offerId;
  final String? deviceLabel;
  final String sas;
  final DateTime expiresAt;

  @override
  List<Object?> get props => [offerId, deviceLabel, sas, expiresAt];
}

class BleStatus extends ContractValue {
  const BleStatus({required this.available, required this.finding, this.adapterName, this.lastResult});

  final bool available;
  final bool finding;
  final String? adapterName;
  final String? lastResult;

  @override
  List<Object?> get props => [available, finding, adapterName, lastResult];
}

// ---------------------------------------------------------------------------------------------------
// Alerts & calls (D4)

enum AlertKind { message, call, system, silent, unknown }

/// A phone notification. Content lives only in memory and is never logged; title/body/otp are omitted for
/// sensitive or hidden apps per settings.
class AlertItem extends ContractValue {
  const AlertItem({
    required this.id,
    required this.phoneId,
    this.packageName,
    this.appLabel,
    this.title,
    this.body,
    required this.when,
    this.isOngoing = false,
    this.isSilent = false,
    this.isSensitive = false,
    this.isStale = false,
    this.otp,
    this.category,
    this.kind = AlertKind.message,
  });

  final String id;
  final PhoneId phoneId;
  final String? packageName;
  final String? appLabel;
  final String? title;
  final String? body;
  final DateTime when;
  final bool isOngoing;
  final bool isSilent;
  final bool isSensitive;
  final bool isStale;

  /// Transient, UI-only (tap to copy). Never logged, never persisted.
  final String? otp;
  final String? category;

  /// B0 addition: §9.5 defines [AlertKind] but no field carries it; defaults keep it add-only.
  final AlertKind kind;

  AlertItem copyWith({bool? isStale}) => AlertItem(
        id: id,
        phoneId: phoneId,
        packageName: packageName,
        appLabel: appLabel,
        title: title,
        body: body,
        when: when,
        isOngoing: isOngoing,
        isSilent: isSilent,
        isSensitive: isSensitive,
        isStale: isStale ?? this.isStale,
        otp: otp,
        category: category,
        kind: kind,
      );

  @override
  List<Object?> get props => [id, phoneId, packageName, appLabel, title, body, when, isOngoing, isSilent, isSensitive, isStale, otp, category, kind];
}

class AlertSnapshot extends ContractValue {
  const AlertSnapshot({this.items = const [], this.quietCount = 0, required this.sequence, required this.listenerHealthy});

  final List<AlertItem> items;
  final int quietCount;
  final int sequence;

  /// The phone's notification listener is bound. False drives an honest warning in the UI.
  final bool listenerHealthy;

  @override
  List<Object?> get props => [items, quietCount, sequence, listenerHealthy];
}

enum CallPhase { idle, ringing, active }

/// Call state with no caller identity, by design.
class CallState extends ContractValue {
  const CallState({required this.phase, required this.since, required this.sequence, this.shared = true, this.canControl = true});

  final CallPhase phase;
  final DateTime since;
  final int sequence;

  /// False while "Calls" is off in Conduit on the phone: a call is an ordinary alert then (X1 2027-01-02).
  final bool shared;

  /// Whether the phone lets this PC answer and end the call (X1 2027-01-02).
  final bool canControl;

  @override
  List<Object?> get props => [phase, since, sequence, shared, canControl];
}

// ---------------------------------------------------------------------------------------------------
// Overlay host (D5)

enum OverlayKind { alert, call }

enum OverlayVariant { toast, banner, callPanel }

enum OverlayPosition { topRight, bottomRight, topCenter }

enum OverlayActionKind { primary, secondary, dismiss }

class OverlayActionSpec extends ContractValue {
  const OverlayActionSpec({required this.id, required this.label, required this.kind});

  final String id;
  final String label;
  final OverlayActionKind kind;

  @override
  List<Object?> get props => [id, label, kind];
}

/// The UI's presentation model for an alert or call. Content is transient.
class AlertPresentation extends ContractValue {
  const AlertPresentation({
    required this.overlayId,
    required this.kind,
    required this.variant,
    this.appLabel,
    this.title,
    this.body,
    this.otp,
    this.actions = const [],
    required this.timeout,
    required this.key,
  });

  final String overlayId;
  final OverlayKind kind;
  final OverlayVariant variant;
  final String? appLabel;
  final String? title;
  final String? body;
  final String? otp;
  final List<OverlayActionSpec> actions;
  final Duration timeout;

  /// Coalescing key (same key replaces the visible overlay).
  final String key;

  @override
  List<Object?> get props => [overlayId, kind, variant, appLabel, title, body, otp, actions, timeout, key];
}

/// What the native overlay host renders (from design tokens). The host never persists it.
class OverlaySpec extends ContractValue {
  const OverlaySpec({
    required this.overlayId,
    required this.kind,
    required this.variant,
    this.title,
    this.body,
    this.appLabel,
    this.actions = const [],
    this.autoDismissAfter,
    this.position = OverlayPosition.topRight,
    this.tokenSet,
  });

  final String overlayId;
  final OverlayKind kind;
  final OverlayVariant variant;
  final String? title;
  final String? body;
  final String? appLabel;
  final List<OverlayActionSpec> actions;
  final Duration? autoDismissAfter;
  final OverlayPosition position;
  final String? tokenSet;

  @override
  List<Object?> get props => [overlayId, kind, variant, title, body, appLabel, actions, autoDismissAfter, position, tokenSet];
}

/// Emitted by the overlay host when the user clicks an action.
class OverlayAction extends ContractValue {
  const OverlayAction({required this.overlayId, required this.actionId, required this.timestamp});

  final String overlayId;
  final String actionId;
  final DateTime timestamp;

  @override
  List<Object?> get props => [overlayId, actionId, timestamp];
}

// ---------------------------------------------------------------------------------------------------
// Clipboard (D6)

enum ClipboardDirection { toPhone, fromPhone }

enum ClipboardKind { text, image }

/// Clipboard metadata only, never the content.
class ClipboardStatus extends ContractValue {
  const ClipboardStatus({required this.enabled, this.lastDirection, this.lastKind, this.lastAt, this.pausedReason});

  final bool enabled;
  final ClipboardDirection? lastDirection;
  final ClipboardKind? lastKind;
  final DateTime? lastAt;

  /// A short reason code ("phoneOffline", "concealed", "oversized"), never content.
  final String? pausedReason;

  @override
  List<Object?> get props => [enabled, lastDirection, lastKind, lastAt, pausedReason];
}

// ---------------------------------------------------------------------------------------------------
// Telemetry & media (D7)

enum PhoneNetwork { none, wifi, cellular, ethernet, unknown }

class Telemetry extends ContractValue {
  const Telemetry({
    this.batteryPercent,
    this.charging,
    this.network,
    this.signal,
    this.wifiSsidKnown,
    this.storageFreeBytes,
    this.storageTotalBytes,
    required this.updatedAt,
    required this.sequence,
  });

  final int? batteryPercent;
  final bool? charging;
  final PhoneNetwork? network;

  /// 0..4 bars.
  final int? signal;
  final bool? wifiSsidKnown;
  final int? storageFreeBytes;
  final int? storageTotalBytes;
  final DateTime updatedAt;
  final int sequence;

  @override
  List<Object?> get props => [batteryPercent, charging, network, signal, wifiSsidKnown, storageFreeBytes, storageTotalBytes, updatedAt, sequence];
}

class MediaMetadata extends ContractValue {
  const MediaMetadata({this.title, this.artist, this.album, this.artwork, this.duration, this.position, this.isPlaying, this.canSeek, this.canNext, this.canPrev});

  final String? title;
  final String? artist;
  final String? album;
  final Uint8List? artwork;
  final Duration? duration;
  final Duration? position;
  final bool? isPlaying;
  final bool? canSeek;
  final bool? canNext;
  final bool? canPrev;

  @override
  List<Object?> get props => [title, artist, album, artwork, duration, position, isPlaying, canSeek, canNext, canPrev];
}

/// [metadata] == null means nothing is playing.
class NowPlaying extends ContractValue {
  const NowPlaying({this.metadata, required this.updatedAt, required this.sequence});

  final MediaMetadata? metadata;
  final DateTime updatedAt;
  final int sequence;

  @override
  List<Object?> get props => [metadata, updatedAt, sequence];
}

enum PlayerAction { play, pause, next, previous, seek }

// ---------------------------------------------------------------------------------------------------
// Files & transfers (D8). Names and paths are user data: never logged.

class VfsEntry extends ContractValue {
  const VfsEntry({required this.path, required this.name, required this.isDirectory, this.size, this.modified, this.mime, this.isMedia, this.hasThumbnail, this.childCount});

  final String path;
  final String name;
  final bool isDirectory;
  final int? size;
  final DateTime? modified;
  final String? mime;
  final bool? isMedia;
  final bool? hasThumbnail;
  final int? childCount;

  @override
  List<Object?> get props => [path, name, isDirectory, size, modified, mime, isMedia, hasThumbnail, childCount];
}

enum VfsRootKind { internal, sdcard, media, downloads, dcim }

class VfsRoot extends ContractValue {
  const VfsRoot({required this.id, required this.label, required this.path, required this.kind});

  final String id;
  final String label;
  final String path;
  final VfsRootKind kind;

  @override
  List<Object?> get props => [id, label, path, kind];
}

class VfsStat extends ContractValue {
  const VfsStat({required this.path, required this.isDirectory, this.size, this.modified, this.mime});

  final String path;
  final bool isDirectory;
  final int? size;
  final DateTime? modified;
  final String? mime;

  @override
  List<Object?> get props => [path, isDirectory, size, modified, mime];
}

enum TransferDirection { download, upload }

enum TransferState { queued, running, paused, done, failed, cancelled }

class TransferInfo extends ContractValue {
  const TransferInfo({
    required this.id,
    required this.direction,
    this.remotePath,
    this.localName,
    this.bytesTotal,
    this.bytesDone = 0,
    required this.state,
    this.error,
    required this.startedAt,
    this.finishedAt,
    required this.sequence,
  });

  final String id;
  final TransferDirection direction;

  /// The UI shows the basename only.
  final String? remotePath;
  final String? localName;
  final int? bytesTotal;
  final int bytesDone;
  final TransferState state;
  final FailureCode? error;
  final DateTime startedAt;
  final DateTime? finishedAt;
  final int sequence;

  bool get isActive => state == TransferState.queued || state == TransferState.running || state == TransferState.paused;

  TransferInfo copyWith({int? bytesDone, TransferState? state, FailureCode? error, DateTime? finishedAt, int? sequence}) => TransferInfo(
        id: id,
        direction: direction,
        remotePath: remotePath,
        localName: localName,
        bytesTotal: bytesTotal,
        bytesDone: bytesDone ?? this.bytesDone,
        state: state ?? this.state,
        error: error ?? this.error,
        startedAt: startedAt,
        finishedAt: finishedAt ?? this.finishedAt,
        sequence: sequence ?? this.sequence,
      );

  @override
  List<Object?> get props => [id, direction, remotePath, localName, bytesTotal, bytesDone, state, error, startedAt, finishedAt, sequence];
}

// ---------------------------------------------------------------------------------------------------
// Apps (D9)

class AppEntry extends ContractValue {
  const AppEntry({required this.packageName, required this.label, this.versionName, this.isSystem, this.isRunning, this.hasIcon = false});

  final String packageName;
  final String label;
  final String? versionName;
  final bool? isSystem;
  final bool? isRunning;
  final bool hasIcon;

  @override
  List<Object?> get props => [packageName, label, versionName, isSystem, isRunning, hasIcon];
}

class AppDetails extends ContractValue {
  const AppDetails({
    required this.packageName,
    required this.label,
    this.versionName,
    this.versionCode,
    this.installer,
    this.firstInstall,
    this.lastUpdate,
    this.storageBytes,
    this.permissionsSummary,
  });

  final String packageName;
  final String label;
  final String? versionName;
  final int? versionCode;
  final String? installer;
  final DateTime? firstInstall;
  final DateTime? lastUpdate;
  final int? storageBytes;
  final String? permissionsSummary;

  @override
  List<Object?> get props => [packageName, label, versionName, versionCode, installer, firstInstall, lastUpdate, storageBytes, permissionsSummary];
}

enum AppOperationKind { install, uninstall, stop, launch }

enum AppOperationState { running, done, failed }

class AppOperation extends ContractValue {
  const AppOperation({required this.id, this.packageName, required this.kind, required this.state, this.failure});

  final String id;
  final String? packageName;
  final AppOperationKind kind;
  final AppOperationState state;
  final FailureCode? failure;

  @override
  List<Object?> get props => [id, packageName, kind, state, failure];
}

/// Android package names: dot-separated identifiers (invariant 13). The UI validates before calling.
final RegExp packageNamePattern = RegExp(r'^[a-zA-Z][a-zA-Z0-9_]*(\.[a-zA-Z][a-zA-Z0-9_]*)+$');

bool isValidPackageName(String name) => name.length <= 255 && packageNamePattern.hasMatch(name);

// ---------------------------------------------------------------------------------------------------
// Handoff & share (D10)

enum HandoffKind { url, file, text, share }

enum HandoffDecision { accept, dismiss }

enum ShareDecision { accept, dismiss }

/// Phone-to-PC handoff. Nothing is opened before the user accepts; [localPath] is valid only in the session cache.
class HandoffRequest extends ContractValue {
  const HandoffRequest({required this.id, required this.phoneId, required this.kind, this.title, this.url, this.localPath, this.mime, required this.receivedAt});

  final String id;
  final PhoneId phoneId;
  final HandoffKind kind;
  final String? title;
  final String? url;
  final String? localPath;
  final String? mime;
  final DateTime receivedAt;

  @override
  List<Object?> get props => [id, phoneId, kind, title, url, localPath, mime, receivedAt];
}

enum ShareKind { text, url, image, file }

/// Incoming share from the phone. Confirm before saving; [preview] lives in memory only.
class IncomingShare extends ContractValue {
  const IncomingShare({required this.id, required this.kind, this.preview, this.mime, this.size, required this.receivedAt});

  final String id;
  final ShareKind kind;
  final String? preview;
  final String? mime;
  final int? size;
  final DateTime receivedAt;

  @override
  List<Object?> get props => [id, kind, preview, mime, size, receivedAt];
}

// ---------------------------------------------------------------------------------------------------
// Mirror, camera, scrcpy & wireless (D11)

enum MirrorRotation { natural, rot90, rot180, rot270 }

enum MirrorEngine { scrcpy, native }

class MirrorOptions extends ContractValue {
  const MirrorOptions({this.maxSize, this.bitrate, this.maxFps, this.rotation, this.screenOff, this.stayAwake, this.showTouches, this.engine = MirrorEngine.scrcpy});

  final int? maxSize;

  /// Bits per second.
  final int? bitrate;
  final int? maxFps;
  final MirrorRotation? rotation;
  final bool? screenOff;
  final bool? stayAwake;
  final bool? showTouches;

  /// [MirrorEngine.native] is offered only when [HostCapabilities.nativeMirrorAvailable].
  final MirrorEngine engine;

  @override
  List<Object?> get props => [maxSize, bitrate, maxFps, rotation, screenOff, stayAwake, showTouches, engine];
}

enum MirrorMode { mirror, camera }

enum CameraFacing { front, back, external }

class MirrorRequest extends ContractValue {
  const MirrorRequest({required this.phoneId, this.mode = MirrorMode.mirror, this.options = const MirrorOptions(), this.record = false, this.cameraFacing, this.cameraId});

  final PhoneId phoneId;
  final MirrorMode mode;
  final MirrorOptions options;

  /// Starts recording with the session (scrcpy records from launch); finalised by `stopRecording`.
  final bool record;
  final CameraFacing? cameraFacing;

  /// Must be one of `cameraOptions(phoneId)`.
  final String? cameraId;

  @override
  List<Object?> get props => [phoneId, mode, options, record, cameraFacing, cameraId];
}

enum MirrorPhase { idle, starting, running, stopping, error }

enum MirrorKind { mirror, camera, pcMode, appWindow }

/// Decision (§9.5): separate `mirror` and `camera` state streams.
class MirrorState extends ContractValue {
  const MirrorState({
    this.sessionId,
    required this.kind,
    required this.phase,
    required this.since,
    this.recording = false,
    this.recordElapsed,
    this.lastError,
    this.windowTitle,
    this.options,
  });

  final String? sessionId;
  final MirrorKind kind;
  final MirrorPhase phase;
  final DateTime since;
  final bool recording;
  final Duration? recordElapsed;
  final FailureCode? lastError;
  final String? windowTitle;
  final MirrorOptions? options;

  MirrorState copyWith({String? sessionId, MirrorPhase? phase, DateTime? since, bool? recording, Duration? recordElapsed, FailureCode? lastError, MirrorOptions? options}) =>
      MirrorState(
        sessionId: sessionId ?? this.sessionId,
        kind: kind,
        phase: phase ?? this.phase,
        since: since ?? this.since,
        recording: recording ?? this.recording,
        recordElapsed: recordElapsed ?? this.recordElapsed,
        lastError: lastError ?? this.lastError,
        windowTitle: windowTitle,
        options: options ?? this.options,
      );

  @override
  List<Object?> get props => [sessionId, kind, phase, since, recording, recordElapsed, lastError, windowTitle, options];
}

class CameraOption extends ContractValue {
  const CameraOption({required this.id, required this.facing, required this.label});

  final String id;
  final CameraFacing facing;
  final String label;

  @override
  List<Object?> get props => [id, facing, label];
}

class ScrcpyStatus extends ContractValue {
  const ScrcpyStatus({required this.available, this.version, required this.pathValid, required this.bundledHashOk});

  final bool available;
  final String? version;

  /// Whether the located binary is valid. No full path in the UI.
  final bool pathValid;
  final bool bundledHashOk;

  @override
  List<Object?> get props => [available, version, pathValid, bundledHashOk];
}

class AdbBridgeInfo extends ContractValue {
  const AdbBridgeInfo({required this.supported, required this.running, this.localPort});

  final bool supported;
  final bool running;

  /// Always bound on 127.0.0.1.
  final int? localPort;

  @override
  List<Object?> get props => [supported, running, localPort];
}

enum WirelessScrcpyState { unavailable, probing, needsCable, ready, failed }

class WirelessScrcpyStatus extends ContractValue {
  const WirelessScrcpyStatus({required this.state, this.detailCode, this.ssid});

  final WirelessScrcpyState state;
  final String? detailCode;

  /// Whether the phone's Wi-Fi name is known. A bool, never the name itself.
  final bool? ssid;

  @override
  List<Object?> get props => [state, detailCode, ssid];
}

// ---------------------------------------------------------------------------------------------------
// PC Mode, app windows, levels, Remote PC (D12)

enum TaskbarPosition { bottom, top, left, right }

class PcModeRequest extends ContractValue {
  const PcModeRequest({
    required this.phoneId,
    this.monitorIndex,
    this.matchMonitorResolution = true,
    this.customWidth,
    this.customHeight,
    this.dpi,
    this.keepAwake = true,
    this.taskbarPosition,
  });

  final PhoneId phoneId;
  final int? monitorIndex;
  final bool matchMonitorResolution;
  final int? customWidth;
  final int? customHeight;
  final int? dpi;
  final bool keepAwake;
  final TaskbarPosition? taskbarPosition;

  @override
  List<Object?> get props => [phoneId, monitorIndex, matchMonitorResolution, customWidth, customHeight, dpi, keepAwake, taskbarPosition];
}

class PcModeState extends ContractValue {
  const PcModeState({required this.active, this.sessionId, this.virtualDisplayId, this.monitorIndex, required this.phase, this.lastError, this.windowCount = 0});

  final bool active;
  final String? sessionId;
  final int? virtualDisplayId;
  final int? monitorIndex;
  final MirrorPhase phase;
  final FailureCode? lastError;
  final int windowCount;

  @override
  List<Object?> get props => [active, sessionId, virtualDisplayId, monitorIndex, phase, lastError, windowCount];
}

class WindowBounds extends ContractValue {
  const WindowBounds({required this.x, required this.y, required this.w, required this.h});

  final int x;
  final int y;
  final int w;
  final int h;

  @override
  List<Object?> get props => [x, y, w, h];
}

class AppWindowInfo extends ContractValue {
  const AppWindowInfo({required this.windowId, required this.packageName, required this.title, this.displayId, this.bounds, this.isFocused = false});

  final String windowId;
  final String packageName;
  final String title;
  final int? displayId;
  final WindowBounds? bounds;
  final bool isFocused;

  @override
  List<Object?> get props => [windowId, packageName, title, displayId, bounds, isFocused];
}

/// Levels with honest availability: a slider is disabled when its flag is false.
class DeviceLevels extends ContractValue {
  const DeviceLevels({this.mediaVolume, this.mediaVolumeMax, this.brightness, required this.levelsAvailable, required this.volumeAvailable, required this.brightnessAvailable});

  /// 0..100.
  final int? mediaVolume;
  final int? mediaVolumeMax;

  /// 0..100.
  final int? brightness;
  final bool levelsAvailable;
  final bool volumeAvailable;
  final bool brightnessAvailable;

  @override
  List<Object?> get props => [mediaVolume, mediaVolumeMax, brightness, levelsAvailable, volumeAvailable, brightnessAvailable];
}

/// Remote PC: the phone controls this PC. Consent is required for every session (§7.4.1).
class RemotePcRequest extends ContractValue {
  const RemotePcRequest({this.phoneId, this.monitorIndex, this.maxFps, this.maxBitrate, this.audio = false, this.requireConsent = true});

  /// Always the connected phone. (§9.5 spells this `ipPhone?`; see the BRIDGE-CONTRACT changelog.)
  final PhoneId? phoneId;
  final int? monitorIndex;
  final int? maxFps;
  final int? maxBitrate;
  final bool audio;
  final bool requireConsent;

  @override
  List<Object?> get props => [phoneId, monitorIndex, maxFps, maxBitrate, audio, requireConsent];
}

class RemotePcState extends ContractValue {
  const RemotePcState({required this.active, required this.phase, this.consentedAt, this.monitorCount = 1, this.selectedMonitor, this.lastError, this.capturingInput = false});

  final bool active;
  final MirrorPhase phase;
  final DateTime? consentedAt;
  final int monitorCount;
  final int? selectedMonitor;
  final FailureCode? lastError;
  final bool capturingInput;

  @override
  List<Object?> get props => [active, phase, consentedAt, monitorCount, selectedMonitor, lastError, capturingInput];
}

// ---------------------------------------------------------------------------------------------------
// Surfaces & live input (D13). No input reaches the phone without an active, user-visible session.

enum TouchPhaseKind { down, move, up, cancel }

class TouchInput extends ContractValue {
  const TouchInput({required this.surfaceId, required this.phase, required this.x, required this.y, this.pointerId, this.pressure});

  final String surfaceId;
  final TouchPhaseKind phase;

  /// Normalized 0..1.
  final double x;

  /// Normalized 0..1.
  final double y;
  final int? pointerId;
  final double? pressure;

  @override
  List<Object?> get props => [surfaceId, phase, x, y, pointerId, pressure];
}

class ScrollInput extends ContractValue {
  const ScrollInput({required this.surfaceId, required this.x, required this.y, required this.dx, required this.dy});

  final String surfaceId;
  final double x;
  final double y;
  final double dx;
  final double dy;

  @override
  List<Object?> get props => [surfaceId, x, y, dx, dy];
}

enum KeyModifier { shift, ctrl, alt, meta }

enum KeyAction { down, up }

class KeyInput extends ContractValue {
  const KeyInput({required this.surfaceId, required this.keyCode, this.modifiers = const {}, required this.action});

  final String surfaceId;

  /// Android KeyEvent code.
  final int keyCode;
  final Set<KeyModifier> modifiers;
  final KeyAction action;

  @override
  List<Object?> get props => [surfaceId, keyCode, modifiers, action];
}

enum EditAction { selectAll, cut, copy, paste, undo, redo }

class EditInput extends ContractValue {
  const EditInput({required this.surfaceId, required this.action});

  final String surfaceId;
  final EditAction action;

  @override
  List<Object?> get props => [surfaceId, action];
}

enum PixelFormat { rgba8888, bgra8888, nv12 }

class SurfaceSize extends ContractValue {
  const SurfaceSize(this.width, this.height);

  final int width;
  final int height;

  @override
  List<Object?> get props => [width, height];
}

/// Present only while a surface is active; never stored.
class SurfaceFrame extends ContractValue {
  const SurfaceFrame({required this.surfaceId, required this.phoneId, required this.size, required this.pixelFormat, required this.frame, required this.sequence, required this.timestamp});

  final String surfaceId;
  final PhoneId phoneId;
  final SurfaceSize size;
  final PixelFormat pixelFormat;
  final Uint8List frame;
  final int sequence;
  final Duration timestamp;

  @override
  List<Object?> get props => [surfaceId, phoneId, size, pixelFormat, frame, sequence, timestamp];
}

enum SurfaceKind { screen, camera, virtualDisplay, appWindow }

class SurfaceInfo extends ContractValue {
  const SurfaceInfo({required this.surfaceId, required this.kind, required this.phoneId, this.width, this.height, required this.active});

  final String surfaceId;
  final SurfaceKind kind;
  final PhoneId phoneId;
  final int? width;
  final int? height;
  final bool active;

  @override
  List<Object?> get props => [surfaceId, kind, phoneId, width, height, active];
}

// ---------------------------------------------------------------------------------------------------
// Host shell, power, focus, dialogs (D14)

enum TrayButton { left, right, middle }

sealed class ShellEvent extends ContractValue {
  const ShellEvent();
}

class HotkeyEvent extends ShellEvent {
  const HotkeyEvent(this.actionId);

  final String actionId;

  @override
  List<Object?> get props => [actionId];
}

class TrayCommandEvent extends ShellEvent {
  const TrayCommandEvent(this.commandId);

  final String commandId;

  @override
  List<Object?> get props => [commandId];
}

class JumpListEvent extends ShellEvent {
  const JumpListEvent(this.taskId);

  final String taskId;

  @override
  List<Object?> get props => [taskId];
}

/// A second launch forwarded to this instance. [args] are untrusted: the UI only matches known flags.
class SecondInstanceEvent extends ShellEvent {
  const SecondInstanceEvent(this.args);

  final List<String> args;

  @override
  List<Object?> get props => [args];
}

/// A `conduit://` link. Untrusted input: the UI accepts only known routes and never opens files or runs
/// anything because of a link.
class DeepLinkEvent extends ShellEvent {
  const DeepLinkEvent(this.uri);

  final Uri uri;

  @override
  List<Object?> get props => [uri];
}

class TrayClickedEvent extends ShellEvent {
  const TrayClickedEvent(this.button);

  final TrayButton button;

  @override
  List<Object?> get props => [button];
}

class HotkeyBinding extends ContractValue {
  const HotkeyBinding({required this.actionId, required this.chord, this.enabled = true});

  final String actionId;

  /// Normalized, e.g. "Ctrl+Alt+M".
  final String chord;
  final bool enabled;

  @override
  List<Object?> get props => [actionId, chord, enabled];
}

class TrayMenuItem extends ContractValue {
  const TrayMenuItem({required this.id, required this.label, this.enabled = true});

  final String id;
  final String label;
  final bool enabled;

  @override
  List<Object?> get props => [id, label, enabled];
}

class JumpListTask extends ContractValue {
  const JumpListTask({required this.id, required this.label});

  final String id;
  final String label;

  @override
  List<Object?> get props => [id, label];
}

enum OverlayIconState { none, connected, searching, problem }

class ShellConfig extends ContractValue {
  const ShellConfig({
    this.hotkeys = const [],
    this.trayMenu = const [],
    this.startMinimized = false,
    this.startOnLogin = false,
    this.closeToTray = true,
    this.jumpListTasks = const [],
    this.overlayIconState = OverlayIconState.none,
    this.systrayTooltip,
  });

  final List<HotkeyBinding> hotkeys;
  final List<TrayMenuItem> trayMenu;
  final bool startMinimized;
  final bool startOnLogin;
  final bool closeToTray;
  final List<JumpListTask> jumpListTasks;
  final OverlayIconState overlayIconState;

  /// No phone content (no alert text, no names).
  final String? systrayTooltip;

  @override
  List<Object?> get props => [hotkeys, trayMenu, startMinimized, startOnLogin, closeToTray, jumpListTasks, overlayIconState, systrayTooltip];
}

class ShellInfo extends ContractValue {
  const ShellInfo({
    required this.trayAvailable,
    this.registeredChords = const [],
    this.failedHotkeys = const [],
    required this.startupEnabled,
    required this.singleInstance,
    required this.overlayHostAvailable,
  });

  final bool trayAvailable;
  final List<String> registeredChords;

  /// Action ids whose chord could not be registered (taken by another app).
  final List<String> failedHotkeys;
  final bool startupEnabled;
  final bool singleInstance;
  final bool overlayHostAvailable;

  @override
  List<Object?> get props => [trayAvailable, registeredChords, failedHotkeys, startupEnabled, singleInstance, overlayHostAvailable];
}

class FileDialogRequest extends ContractValue {
  const FileDialogRequest({this.title, this.extensions, this.initialDirectory, this.suggestedName, this.multiSelect});

  final String? title;

  /// Without dots: ["apk"], ["jpg", "png"].
  final List<String>? extensions;
  final String? initialDirectory;
  final String? suggestedName;
  final bool? multiSelect;

  @override
  List<Object?> get props => [title, extensions, initialDirectory, suggestedName, multiSelect];
}

class PowerState extends ContractValue {
  const PowerState({required this.suspended, required this.onBattery, this.batteryPercent, required this.keepAwakeHeld, required this.changedAt});

  final bool suspended;
  final bool onBattery;
  final int? batteryPercent;
  final bool keepAwakeHeld;
  final DateTime changedAt;

  @override
  List<Object?> get props => [suspended, onBattery, batteryPercent, keepAwakeHeld, changedAt];
}

/// Maps SHQueryUserNotificationState.
enum FocusMode { normal, quietHours, presentation, fullScreenApp, locked, unknown }

class FocusState extends ContractValue {
  const FocusState({required this.mode});

  final FocusMode mode;

  @override
  List<Object?> get props => [mode];
}

// ---------------------------------------------------------------------------------------------------
// Settings (D14). Persisted by conduit_host; never secrets; every field has a default.

enum AppLook { pixel, liquidGlass }

/// Light, dark or follow Windows (X1, 2026-12-31). Terminal and user themes keep their own darkness.
enum ColorMode { system, light, dark }

/// What overlay alerts do while Windows is in Focus / quiet hours / presentation / full screen (W-P3-09).
enum FocusBehavior { deliver, queue, suppress }

/// Per-app alert rule, keyed by package name in [ConnectionSettings.notificationRules].
enum AlertRule { show, quiet, hide }

class ConnectionSettings extends ContractValue {
  const ConnectionSettings({
    this.transportMode = TransportMode.auto,
    this.useNetworkCable = false,
    this.cableInterfaceIndex,
    this.wirelessScrcpyEnabled,
    this.hideSensitiveApps = true,
    this.notificationRules = const {},
  });

  final TransportMode transportMode;
  final bool useNetworkCable;
  final int? cableInterfaceIndex;
  final bool? wirelessScrcpyEnabled;
  final bool hideSensitiveApps;
  final Map<String, AlertRule> notificationRules;

  ConnectionSettings apply(ConnectionSettingsPatch? p) => p == null
      ? this
      : ConnectionSettings(
          transportMode: p.transportMode ?? transportMode,
          useNetworkCable: p.useNetworkCable ?? useNetworkCable,
          cableInterfaceIndex: p.clearCableInterface ? null : (p.cableInterfaceIndex ?? cableInterfaceIndex),
          wirelessScrcpyEnabled: p.wirelessScrcpyEnabled ?? wirelessScrcpyEnabled,
          hideSensitiveApps: p.hideSensitiveApps ?? hideSensitiveApps,
          notificationRules: p.notificationRules ?? notificationRules,
        );

  @override
  List<Object?> get props => [transportMode, useNetworkCable, cableInterfaceIndex, wirelessScrcpyEnabled, hideSensitiveApps, notificationRules];
}

class AlertSettings extends ContractValue {
  const AlertSettings({
    this.overlayEnabled = true,
    this.overlayPosition = OverlayPosition.topRight,
    this.overlayTimeout = const Duration(seconds: 6),
    this.focusModeBehavior = FocusBehavior.queue,
    this.callOverlayEnabled = true,
    this.genericSystemToast = false,
    this.otpActions = true,
  });

  final bool overlayEnabled;
  final OverlayPosition overlayPosition;
  final Duration overlayTimeout;
  final FocusBehavior focusModeBehavior;
  final bool callOverlayEnabled;

  /// Off by default (W-P3-14). Even when on, the toast carries a [GenericToastKind] only.
  final bool genericSystemToast;
  final bool otpActions;

  AlertSettings apply(AlertSettingsPatch? p) => p == null
      ? this
      : AlertSettings(
          overlayEnabled: p.overlayEnabled ?? overlayEnabled,
          overlayPosition: p.overlayPosition ?? overlayPosition,
          overlayTimeout: p.overlayTimeout ?? overlayTimeout,
          focusModeBehavior: p.focusModeBehavior ?? focusModeBehavior,
          callOverlayEnabled: p.callOverlayEnabled ?? callOverlayEnabled,
          genericSystemToast: p.genericSystemToast ?? genericSystemToast,
          otpActions: p.otpActions ?? otpActions,
        );

  @override
  List<Object?> get props => [overlayEnabled, overlayPosition, overlayTimeout, focusModeBehavior, callOverlayEnabled, genericSystemToast, otpActions];
}

class ClipboardSettings extends ContractValue {
  const ClipboardSettings({this.syncEnabled = true});

  final bool syncEnabled;

  ClipboardSettings apply(ClipboardSettingsPatch? p) => p == null ? this : ClipboardSettings(syncEnabled: p.syncEnabled ?? syncEnabled);

  @override
  List<Object?> get props => [syncEnabled];
}

class FileSettings extends ContractValue {
  const FileSettings({this.incomingFolder = '/sdcard/Download/Conduit', this.confirmDelete = true});

  /// Phone folder for files sent from this PC. Jailed under /sdcard.
  final String incomingFolder;
  final bool confirmDelete;

  FileSettings apply(FileSettingsPatch? p) => p == null ? this : FileSettings(incomingFolder: p.incomingFolder ?? incomingFolder, confirmDelete: p.confirmDelete ?? confirmDelete);

  @override
  List<Object?> get props => [incomingFolder, confirmDelete];
}

class MirrorSettings extends ContractValue {
  const MirrorSettings({this.options = const MirrorOptions(), this.keepAwake = true, this.engine = MirrorEngine.scrcpy});

  final MirrorOptions options;

  /// Keep this PC awake while mirroring (W-P3-15).
  final bool keepAwake;
  final MirrorEngine engine;

  MirrorSettings apply(MirrorSettingsPatch? p) =>
      p == null ? this : MirrorSettings(options: p.options ?? options, keepAwake: p.keepAwake ?? keepAwake, engine: p.engine ?? engine);

  @override
  List<Object?> get props => [options, keepAwake, engine];
}

class ShellSettings extends ContractValue {
  const ShellSettings({this.startMinimized = false, this.startOnLogin = false, this.closeToTray = true, this.hotkeys = const [], this.mediaControls = false, this.jumpList = true, this.taskbarBadge = true});

  final bool startMinimized;
  final bool startOnLogin;
  final bool closeToTray;
  final List<HotkeyBinding> hotkeys;

  /// What the phone plays shows in Windows' media controls (A4, add-only). Off by default: other programs can read it there.
  final bool mediaControls;

  /// Tasks on the taskbar button's menu, and the badge on it (A9, add-only).
  final bool jumpList;
  final bool taskbarBadge;

  ShellSettings apply(ShellSettingsPatch? p) => p == null
      ? this
      : ShellSettings(
          startMinimized: p.startMinimized ?? startMinimized,
          startOnLogin: p.startOnLogin ?? startOnLogin,
          closeToTray: p.closeToTray ?? closeToTray,
          hotkeys: p.hotkeys ?? hotkeys,
          mediaControls: p.mediaControls ?? mediaControls,
          jumpList: p.jumpList ?? jumpList,
          taskbarBadge: p.taskbarBadge ?? taskbarBadge,
        );

  @override
  List<Object?> get props => [startMinimized, startOnLogin, closeToTray, hotkeys, mediaControls, jumpList, taskbarBadge];
}

class AppearanceSettings extends ContractValue {
  const AppearanceSettings({this.look = AppLook.pixel, this.themeId, this.reduceMotion = false, this.compact = false, this.colorMode = ColorMode.dark, this.glassTint = 0.5});

  final AppLook look;

  /// `monet:<preset>` (pixel_blue, sage, terracotta, lavender, monochrome), `terminal:<name>` or `custom:<file>`.
  final String? themeId;
  final bool reduceMotion;
  final bool compact;

  /// X1 2026-12-31, add-only. Dark by default, like the Mac app.
  final ColorMode colorMode;

  /// X1 2026-12-31, add-only. Liquid Glass slider: 0 = Clear, 1 = Tinted. Ignored by the Pixel look.
  final double glassTint;

  AppearanceSettings apply(AppearanceSettingsPatch? p) => p == null
      ? this
      : AppearanceSettings(
          look: p.look ?? look,
          themeId: p.themeId ?? themeId,
          reduceMotion: p.reduceMotion ?? reduceMotion,
          compact: p.compact ?? compact,
          colorMode: p.colorMode ?? colorMode,
          glassTint: (p.glassTint ?? glassTint).clamp(0.0, 1.0),
        );

  @override
  List<Object?> get props => [look, themeId, reduceMotion, compact, colorMode, glassTint];
}

class AdvancedSettings extends ContractValue {
  const AdvancedSettings({this.vaultLockEnabled = false, this.bleProximityLock = false, this.proximityGraceSeconds = 30});

  final bool vaultLockEnabled;
  final bool bleProximityLock;
  final int proximityGraceSeconds;

  AdvancedSettings apply(AdvancedSettingsPatch? p) => p == null
      ? this
      : AdvancedSettings(
          vaultLockEnabled: p.vaultLockEnabled ?? vaultLockEnabled,
          bleProximityLock: p.bleProximityLock ?? bleProximityLock,
          proximityGraceSeconds: p.proximityGraceSeconds ?? proximityGraceSeconds,
        );

  @override
  List<Object?> get props => [vaultLockEnabled, bleProximityLock, proximityGraceSeconds];
}

class AppSettings extends ContractValue {
  const AppSettings({
    this.schemaVersion = currentSchemaVersion,
    this.activePhoneId,
    this.connection = const ConnectionSettings(),
    this.alerts = const AlertSettings(),
    this.clipboard = const ClipboardSettings(),
    this.files = const FileSettings(),
    this.mirror = const MirrorSettings(),
    this.shell = const ShellSettings(),
    this.appearance = const AppearanceSettings(),
    this.advanced = const AdvancedSettings(),
    this.onboardingDone = false,
  });

  static const int currentSchemaVersion = 1;

  final int schemaVersion;
  final PhoneId? activePhoneId;
  final ConnectionSettings connection;
  final AlertSettings alerts;
  final ClipboardSettings clipboard;
  final FileSettings files;
  final MirrorSettings mirror;
  final ShellSettings shell;
  final AppearanceSettings appearance;
  final AdvancedSettings advanced;

  /// First-run setup was finished, skipped or left for demo mode (X1 2026-12-31, add-only).
  final bool onboardingDone;

  AppSettings apply(SettingsPatch p) => AppSettings(
        schemaVersion: schemaVersion,
        activePhoneId: p.activePhoneId ?? activePhoneId,
        connection: connection.apply(p.connection),
        alerts: alerts.apply(p.alerts),
        clipboard: clipboard.apply(p.clipboard),
        files: files.apply(p.files),
        mirror: mirror.apply(p.mirror),
        shell: shell.apply(p.shell),
        appearance: appearance.apply(p.appearance),
        advanced: advanced.apply(p.advanced),
        onboardingDone: p.onboardingDone ?? onboardingDone,
      );

  @override
  List<Object?> get props => [schemaVersion, activePhoneId, connection, alerts, clipboard, files, mirror, shell, appearance, advanced, onboardingDone];
}

// SettingsPatch: the same shape as AppSettings; null means "unchanged".

class ConnectionSettingsPatch extends ContractValue {
  const ConnectionSettingsPatch({
    this.transportMode,
    this.useNetworkCable,
    this.cableInterfaceIndex,
    this.clearCableInterface = false,
    this.wirelessScrcpyEnabled,
    this.hideSensitiveApps,
    this.notificationRules,
  });

  final TransportMode? transportMode;
  final bool? useNetworkCable;
  final int? cableInterfaceIndex;

  /// Sets [ConnectionSettings.cableInterfaceIndex] back to null ("any adapter").
  final bool clearCableInterface;
  final bool? wirelessScrcpyEnabled;
  final bool? hideSensitiveApps;
  final Map<String, AlertRule>? notificationRules;

  @override
  List<Object?> get props => [transportMode, useNetworkCable, cableInterfaceIndex, clearCableInterface, wirelessScrcpyEnabled, hideSensitiveApps, notificationRules];
}

class AlertSettingsPatch extends ContractValue {
  const AlertSettingsPatch({this.overlayEnabled, this.overlayPosition, this.overlayTimeout, this.focusModeBehavior, this.callOverlayEnabled, this.genericSystemToast, this.otpActions});

  final bool? overlayEnabled;
  final OverlayPosition? overlayPosition;
  final Duration? overlayTimeout;
  final FocusBehavior? focusModeBehavior;
  final bool? callOverlayEnabled;
  final bool? genericSystemToast;
  final bool? otpActions;

  @override
  List<Object?> get props => [overlayEnabled, overlayPosition, overlayTimeout, focusModeBehavior, callOverlayEnabled, genericSystemToast, otpActions];
}

class ClipboardSettingsPatch extends ContractValue {
  const ClipboardSettingsPatch({this.syncEnabled});

  final bool? syncEnabled;

  @override
  List<Object?> get props => [syncEnabled];
}

class FileSettingsPatch extends ContractValue {
  const FileSettingsPatch({this.incomingFolder, this.confirmDelete});

  final String? incomingFolder;
  final bool? confirmDelete;

  @override
  List<Object?> get props => [incomingFolder, confirmDelete];
}

class MirrorSettingsPatch extends ContractValue {
  const MirrorSettingsPatch({this.options, this.keepAwake, this.engine});

  final MirrorOptions? options;
  final bool? keepAwake;
  final MirrorEngine? engine;

  @override
  List<Object?> get props => [options, keepAwake, engine];
}

class ShellSettingsPatch extends ContractValue {
  const ShellSettingsPatch({this.startMinimized, this.startOnLogin, this.closeToTray, this.hotkeys, this.mediaControls, this.jumpList, this.taskbarBadge});

  final bool? startMinimized;
  final bool? startOnLogin;
  final bool? closeToTray;
  final List<HotkeyBinding>? hotkeys;
  final bool? mediaControls;
  final bool? jumpList;
  final bool? taskbarBadge;

  @override
  List<Object?> get props => [startMinimized, startOnLogin, closeToTray, hotkeys, mediaControls, jumpList, taskbarBadge];
}

class AppearanceSettingsPatch extends ContractValue {
  const AppearanceSettingsPatch({this.look, this.themeId, this.reduceMotion, this.compact, this.colorMode, this.glassTint});

  final AppLook? look;
  final String? themeId;
  final bool? reduceMotion;
  final bool? compact;
  final ColorMode? colorMode;
  final double? glassTint;

  @override
  List<Object?> get props => [look, themeId, reduceMotion, compact, colorMode, glassTint];
}

class AdvancedSettingsPatch extends ContractValue {
  const AdvancedSettingsPatch({this.vaultLockEnabled, this.bleProximityLock, this.proximityGraceSeconds});

  final bool? vaultLockEnabled;
  final bool? bleProximityLock;
  final int? proximityGraceSeconds;

  @override
  List<Object?> get props => [vaultLockEnabled, bleProximityLock, proximityGraceSeconds];
}

class SettingsPatch extends ContractValue {
  const SettingsPatch({this.activePhoneId, this.connection, this.alerts, this.clipboard, this.files, this.mirror, this.shell, this.appearance, this.advanced, this.onboardingDone});

  final PhoneId? activePhoneId;
  final ConnectionSettingsPatch? connection;
  final AlertSettingsPatch? alerts;
  final ClipboardSettingsPatch? clipboard;
  final FileSettingsPatch? files;
  final MirrorSettingsPatch? mirror;
  final ShellSettingsPatch? shell;
  final AppearanceSettingsPatch? appearance;
  final AdvancedSettingsPatch? advanced;
  final bool? onboardingDone;

  @override
  List<Object?> get props => [activePhoneId, connection, alerts, clipboard, files, mirror, shell, appearance, advanced, onboardingDone];
}

// ---------------------------------------------------------------------------------------------------
// Diagnostics & problems (D14)

enum CheckStatus { ok, warn, fail, skipped }

/// One diagnostics row. No serials, content or paths with user names.
class DiagnosticCheck extends ContractValue {
  const DiagnosticCheck({required this.id, required this.label, required this.status, this.safeDetail, this.fixHint});

  final String id;
  final String label;
  final CheckStatus status;
  final String? safeDetail;
  final String? fixHint;

  @override
  List<Object?> get props => [id, label, status, safeDetail, fixHint];
}

class DiagnosticsReport extends ContractValue {
  const DiagnosticsReport({required this.generatedAt, this.checks = const [], required this.appInfo, required this.capabilities});

  final DateTime generatedAt;
  final List<DiagnosticCheck> checks;
  final AppInfo appInfo;
  final HostCapabilities capabilities;

  @override
  List<Object?> get props => [generatedAt, checks, appInfo, capabilities];
}

enum ProblemSeverity { info, warn, error }

/// From the core `problems` surface.
class Problem extends ContractValue {
  const Problem({required this.id, required this.severity, required this.message, required this.since, this.count = 1});

  final String id;
  final ProblemSeverity severity;
  final String message;
  final DateTime since;
  final int count;

  @override
  List<Object?> get props => [id, severity, message, since, count];
}

// ---------------------------------------------------------------------------------------------------
// Windows-exclusive reserved models (D15)

class VaultStatus extends ContractValue {
  const VaultStatus({required this.helloAvailable, required this.lockEnabled, required this.locked, this.lastVerifiedAt});

  final bool helloAvailable;
  final bool lockEnabled;
  final bool locked;
  final DateTime? lastVerifiedAt;

  @override
  List<Object?> get props => [helloAvailable, lockEnabled, locked, lastVerifiedAt];
}

class ProximityLockState extends ContractValue {
  const ProximityLockState({required this.enabled, required this.available, required this.engaged, this.lastRssi, this.pausedReason});

  final bool enabled;
  final bool available;
  final bool engaged;

  /// Signal strength only, no location.
  final int? lastRssi;
  final String? pausedReason;

  @override
  List<Object?> get props => [enabled, available, engaged, lastRssi, pausedReason];
}

enum ShellIntegrationKind { sendToPhone, shareTarget, jumpList, overlayIcon }

class ShellIntegrationStatus extends ContractValue {
  const ShellIntegrationStatus({required this.kind, required this.enabled, required this.available, this.detail});

  final ShellIntegrationKind kind;
  final bool enabled;
  final bool available;
  final String? detail;

  @override
  List<Object?> get props => [kind, enabled, available, detail];
}

/// Files handed over by Explorer "Send to phone". Nothing uploads before the user accepts.
class IncomingShellFiles extends ContractValue {
  const IncomingShellFiles({required this.id, required this.paths, required this.receivedAt});

  final String id;
  final List<String> paths;
  final DateTime receivedAt;

  @override
  List<Object?> get props => [id, paths, receivedAt];
}

class CloudFilesStatus extends ContractValue {
  const CloudFilesStatus({required this.available, required this.mounted, this.phoneId, this.detail});

  final bool available;
  final bool mounted;
  final PhoneId? phoneId;
  final String? detail;

  @override
  List<Object?> get props => [available, mounted, phoneId, detail];
}

/// The only input the generic Windows toast builder accepts (W-P3-14): fixed strings, never phone content.
enum GenericToastKind { phoneAlert, call, transferDone }
