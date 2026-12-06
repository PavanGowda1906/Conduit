// Port of macos/Conduit/Scrcpy/ScrcpyConfig.swift: pure value types describing one scrcpy 5.0.1
// session. No I/O: `ScrcpyCommandBuilder` turns a config into an argument array (never a shell
// string), and `ScrcpySessionManager` runs it.

import 'dart:io' show Platform;

import 'package:flutter/widgets.dart' show StringCharacters;

enum ScrcpyVideoCodec { h264, h265 }

/// SDL render driver hint (`--render-driver`). Metal is pinned on macOS, Direct3D on Windows,
/// OpenGL on Linux.
enum ScrcpyRenderDriver {
  metal('metal', 'Metal'),
  direct3d('direct3d', 'Direct3D'),
  opengl('opengl', 'OpenGL'),
  software('software', 'Software');

  const ScrcpyRenderDriver(this.arg, this.displayName);

  /// The value scrcpy 5.0.1 accepts (`scrcpy --help`: direct3d, opengl, opengles2, opengles,
  /// metal, software).
  final String arg;
  final String displayName;

  /// The renderer pinned for this platform.
  static ScrcpyRenderDriver get platformDefault => forOs(Platform.operatingSystem);

  static ScrcpyRenderDriver forOs(String os) => switch (os) {
        'windows' => direct3d,
        'macos' => metal,
        _ => opengl,
      };
}

/// `--capture-orientation` lock for screen mirroring.
sealed class ScrcpyRotationLock {
  const ScrcpyRotationLock();

  /// Follows the phone's display rotation (scrcpy default).
  static const unlocked = RotationUnlocked();

  /// Locked to whatever the display orientation is at launch (`@`).
  static const initial = RotationInitial();
}

final class RotationUnlocked extends ScrcpyRotationLock {
  const RotationUnlocked();
  @override
  bool operator ==(Object other) => other is RotationUnlocked;
  @override
  int get hashCode => 1;
}

final class RotationInitial extends ScrcpyRotationLock {
  const RotationInitial();
  @override
  bool operator ==(Object other) => other is RotationInitial;
  @override
  int get hashCode => 2;
}

/// Locked relative to the natural orientation (`@0`, `@90`, `@180`, `@270`).
final class RotationLocked extends ScrcpyRotationLock {
  const RotationLocked(this.degrees);
  final int degrees;
  @override
  bool operator ==(Object other) => other is RotationLocked && other.degrees == degrees;
  @override
  int get hashCode => Object.hash(3, degrees);
}

enum ScrcpyQualityPreset {
  balanced,
  sharp,
  lowLatency,

  /// Applied automatically on the Wi-Fi bridge when the user is on untouched Balanced. The quality
  /// chips list their presets explicitly and do not offer this one.
  wifi,
}

class ScrcpyScreenOptions {
  const ScrcpyScreenOptions({
    this.maxSize,
    this.maxFps,
    this.bitRate,
    this.codec = ScrcpyVideoCodec.h264,
    this._renderDriver,
    this.rotationLock = ScrcpyRotationLock.unlocked,
    this.flexDisplay = false,
    this.audioEnabled = true,
    this.stayAwake = false,
    this.screenOff = false,
    this.alwaysOnTop = false,
    this.borderless = false,
    this.recordPath,
  });

  /// Longest side in pixels (`--max-size`); null keeps the native resolution.
  final int? maxSize;
  final int? maxFps;

  /// Video bit rate in bits per second.
  final int? bitRate;
  final ScrcpyVideoCodec codec;
  final ScrcpyRenderDriver? _renderDriver;
  ScrcpyRenderDriver get renderDriver => _renderDriver ?? ScrcpyRenderDriver.platformDefault;
  final ScrcpyRotationLock rotationLock;
  final bool flexDisplay;
  final bool audioEnabled;
  final bool stayAwake;
  final bool screenOff;
  final bool alwaysOnTop;
  final bool borderless;

  /// Absolute `.mp4` / `.mkv` path for `--record`.
  final String? recordPath;

  static ScrcpyScreenOptions preset(ScrcpyQualityPreset p) => const ScrcpyScreenOptions().applying(p);

  static const _keep = Object();

  /// `copyWith` that can also clear the nullable fields (pass `null` explicitly).
  ScrcpyScreenOptions copyWith({
    Object? maxSize = _keep,
    Object? maxFps = _keep,
    Object? bitRate = _keep,
    ScrcpyVideoCodec? codec,
    ScrcpyRenderDriver? renderDriver,
    ScrcpyRotationLock? rotationLock,
    bool? flexDisplay,
    bool? audioEnabled,
    bool? stayAwake,
    bool? screenOff,
    bool? alwaysOnTop,
    bool? borderless,
    Object? recordPath = _keep,
  }) =>
      ScrcpyScreenOptions(
        maxSize: identical(maxSize, _keep) ? this.maxSize : maxSize as int?,
        maxFps: identical(maxFps, _keep) ? this.maxFps : maxFps as int?,
        bitRate: identical(bitRate, _keep) ? this.bitRate : bitRate as int?,
        codec: codec ?? this.codec,
        renderDriver: renderDriver ?? _renderDriver,
        rotationLock: rotationLock ?? this.rotationLock,
        flexDisplay: flexDisplay ?? this.flexDisplay,
        audioEnabled: audioEnabled ?? this.audioEnabled,
        stayAwake: stayAwake ?? this.stayAwake,
        screenOff: screenOff ?? this.screenOff,
        alwaysOnTop: alwaysOnTop ?? this.alwaysOnTop,
        borderless: borderless ?? this.borderless,
        recordPath: identical(recordPath, _keep) ? this.recordPath : recordPath as String?,
      );

  /// Replaces only the quality knobs (size, fps, bit rate, codec). The render driver, rotation lock
  /// and every window / power option are kept.
  ScrcpyScreenOptions applying(ScrcpyQualityPreset p) => switch (p) {
        ScrcpyQualityPreset.balanced => copyWith(maxSize: 1920, maxFps: 60, bitRate: 8000000, codec: ScrcpyVideoCodec.h264),
        ScrcpyQualityPreset.sharp => copyWith(maxSize: null, maxFps: 60, bitRate: 16000000, codec: ScrcpyVideoCodec.h265),
        ScrcpyQualityPreset.lowLatency => copyWith(maxSize: 1280, maxFps: 60, bitRate: 4000000, codec: ScrcpyVideoCodec.h264),
        ScrcpyQualityPreset.wifi => copyWith(maxSize: 1600, maxFps: 60, bitRate: 6000000, codec: ScrcpyVideoCodec.h264),
      };

  /// The quality knobs are exactly Balanced's, i.e. the user has not chosen anything else.
  bool get isUntouchedBalanced => applying(ScrcpyQualityPreset.balanced) == this;

  List<Object?> get _props => [
        maxSize, maxFps, bitRate, codec, renderDriver, rotationLock, flexDisplay, audioEnabled, //
        stayAwake, screenOff, alwaysOnTop, borderless, recordPath,
      ];

  @override
  bool operator ==(Object other) => other is ScrcpyScreenOptions && _listEq(other._props, _props);
  @override
  int get hashCode => Object.hashAll(_props);
}

/// `--window-x/-y/-width/-height`: content rect, origin at the top-left of the primary screen.
class ScrcpyWindowFrame {
  const ScrcpyWindowFrame({required this.x, required this.y, required this.width, required this.height});
  final int x;
  final int y;
  final int width;
  final int height;

  @override
  bool operator ==(Object other) =>
      other is ScrcpyWindowFrame && other.x == x && other.y == y && other.width == width && other.height == height;
  @override
  int get hashCode => Object.hash(x, y, width, height);
}

/// `--mouse`: `sdk` keeps the PC pointer free; `uhid` captures it inside the window.
enum ScrcpyMouseMode { sdk, uhid }

/// `--display-ime-policy` for scrcpy's virtual display.
enum ScrcpyDisplayImePolicy { local, fallback, hide }

/// `--keyboard`: `uhid` simulates a real HID keyboard; `sdk` injects Android key events.
enum ScrcpyKeyboardMode { sdk, uhid }

/// 1-Click PC Mode: a separate virtual display sized like a desktop monitor. Optional fields add
/// their flag only when set.
class ScrcpyDesktopOptions {
  const ScrcpyDesktopOptions({
    this.width = 1920,
    this.height = 1080,
    this.dpi = 160,
    this._renderDriver,
    this.audioEnabled = true,
    this.startApp,
    this.codec,
    this.bitRate,
    this.maxFps,
    this.windowFrame,
    this.borderless = false,
    this.keyboard,
    this.mouse,
    this.mouseBind,
    this.imePolicy,
    this.moveAppsToPhoneOnClose = false,
    this.systemDecorations = true,
  });

  final int width;
  final int height;
  final int dpi;
  final ScrcpyRenderDriver? _renderDriver;
  ScrcpyRenderDriver get renderDriver => _renderDriver ?? ScrcpyRenderDriver.platformDefault;
  final bool audioEnabled;
  final String? startApp;
  final ScrcpyVideoCodec? codec;

  /// Video bit rate in bits per second.
  final int? bitRate;
  final int? maxFps;
  final ScrcpyWindowFrame? windowFrame;
  final bool borderless;
  final ScrcpyKeyboardMode? keyboard;
  final ScrcpyMouseMode? mouse;

  /// `--mouse-bind`, e.g. `++++:bhsn` forwards every click and keeps the shortcuts on Shift.
  final String? mouseBind;
  final ScrcpyDisplayImePolicy? imePolicy;

  /// `--no-vd-destroy-content`: apps move to the phone screen when PC Mode closes.
  final bool moveAppsToPhoneOnClose;

  /// `false` adds `--no-vd-system-decorations`.
  final bool systemDecorations;

  /// Bit rate cap on the encrypted Wi-Fi bridge.
  static const bridgeBitRate = 8000000;

  ScrcpyDesktopOptions withBitRate(int? b) => ScrcpyDesktopOptions(
        width: width, height: height, dpi: dpi, renderDriver: _renderDriver, audioEnabled: audioEnabled, //
        startApp: startApp, codec: codec, bitRate: b, maxFps: maxFps, windowFrame: windowFrame,
        borderless: borderless, keyboard: keyboard, mouse: mouse, mouseBind: mouseBind, imePolicy: imePolicy,
        moveAppsToPhoneOnClose: moveAppsToPhoneOnClose, systemDecorations: systemDecorations,
      );

  List<Object?> get _props => [
        width, height, dpi, renderDriver, audioEnabled, startApp, codec, bitRate, maxFps, windowFrame, //
        borderless, keyboard, mouse, mouseBind, imePolicy, moveAppsToPhoneOnClose, systemDecorations,
      ];

  @override
  bool operator ==(Object other) => other is ScrcpyDesktopOptions && _listEq(other._props, _props);
  @override
  int get hashCode => Object.hashAll(_props);
}

enum ScrcpyCameraFacing {
  back,
  front;

  ScrcpyCameraFacing get toggled => this == back ? front : back;
}

sealed class ScrcpyCameraAspectRatio {
  const ScrcpyCameraAspectRatio();
  static const sensor = CameraAspectSensor();
  static const fourByThree = CameraAspectRatio(4, 3);
  static const sixteenByNine = CameraAspectRatio(16, 9);
}

final class CameraAspectSensor extends ScrcpyCameraAspectRatio {
  const CameraAspectSensor();
  @override
  bool operator ==(Object other) => other is CameraAspectSensor;
  @override
  int get hashCode => 11;
}

final class CameraAspectRatio extends ScrcpyCameraAspectRatio {
  const CameraAspectRatio(this.width, this.height);
  final int width;
  final int height;
  @override
  bool operator ==(Object other) => other is CameraAspectRatio && other.width == width && other.height == height;
  @override
  int get hashCode => Object.hash(width, height);
}

/// `--record-format` for a camera recording. MKV stays playable if the recording is cut off.
enum ScrcpyRecordFormat {
  mp4,
  mkv;

  /// The format a `.mp4` / `.mkv` extension implies (case-insensitive), null for anything else.
  static ScrcpyRecordFormat? fromExtension(String ext) => switch (ext.toLowerCase()) {
        'mp4' => mp4,
        'mkv' => mkv,
        _ => null,
      };
}

class ScrcpyCameraOptions {
  const ScrcpyCameraOptions({
    this.facing = ScrcpyCameraFacing.back,
    this.aspectRatio,
    this.maxSize,
    this.zoom,
    this.torch = false,
    this.captureOrientation = '0',
    this._renderDriver,
    this.audioEnabled = false,
    this.recordPath,
    this.recordFormat,
    this.recordAudio = false,
  });

  final ScrcpyCameraFacing facing;
  final ScrcpyCameraAspectRatio? aspectRatio;

  /// Longest side cap (`--max-size`); keeps high-MP phone cameras within hardware encoder limits.
  final int? maxSize;

  /// Initial zoom (1.0 = no zoom); null leaves the camera default.
  final double? zoom;

  /// Back lens only; ignored for the front camera.
  final bool torch;

  /// `--capture-orientation` value: "0", "90", "180" or "270".
  final String captureOrientation;
  final ScrcpyRenderDriver? _renderDriver;
  ScrcpyRenderDriver get renderDriver => _renderDriver ?? ScrcpyRenderDriver.platformDefault;

  /// Plays the phone microphone on the PC. Off by default.
  final bool audioEnabled;

  /// Absolute `.mp4` / `.mkv` path for `--record`; null previews without recording.
  final String? recordPath;

  /// `--record-format`; null lets scrcpy pick from the extension. Must match the extension.
  final ScrcpyRecordFormat? recordFormat;

  /// Records the phone microphone with the video (`--audio-source=mic`). Only read while recording.
  final bool recordAudio;

  bool get isRecording => recordPath != null;

  /// The microphone is captured: for the recording while one runs, else for playback.
  bool get capturesAudio => isRecording ? recordAudio : audioEnabled;

  /// The captured microphone is also played on the PC.
  bool get playsAudio => capturesAudio && audioEnabled;

  /// The same camera settings with recording fields.
  ScrcpyCameraOptions withRecording({String? path, ScrcpyRecordFormat? format, bool audio = false}) => ScrcpyCameraOptions(
        facing: facing, aspectRatio: aspectRatio, maxSize: maxSize, zoom: zoom, torch: torch, //
        captureOrientation: captureOrientation, renderDriver: _renderDriver, audioEnabled: audioEnabled,
        recordPath: path, recordFormat: format, recordAudio: audio,
      );

  /// The same camera settings without any recording fields.
  ScrcpyCameraOptions get previewOnly => withRecording();

  List<Object?> get _props => [
        facing, aspectRatio, maxSize, zoom, torch, captureOrientation, renderDriver, audioEnabled, //
        recordPath, recordFormat, recordAudio,
      ];

  @override
  bool operator ==(Object other) => other is ScrcpyCameraOptions && _listEq(other._props, _props);
  @override
  int get hashCode => Object.hashAll(_props);
}

/// One phone app in its own virtual display window.
class ScrcpyAppWindowOptions {
  const ScrcpyAppWindowOptions({
    required this.package,
    this.width,
    this.height,
    this.dpi,
    this._renderDriver,
    this.keyboard,
    this.mouse,
    this.mouseBind,
    this.imePolicy,
  });

  final String package;
  final int? width;
  final int? height;
  final int? dpi;
  final ScrcpyRenderDriver? _renderDriver;
  ScrcpyRenderDriver get renderDriver => _renderDriver ?? ScrcpyRenderDriver.platformDefault;
  final ScrcpyKeyboardMode? keyboard;
  final ScrcpyMouseMode? mouse;
  final String? mouseBind;
  final ScrcpyDisplayImePolicy? imePolicy;

  /// The App Window Conduit opens from the Apps tab: a phone-sized display with a HID keyboard whose
  /// soft keyboard shows in the window, and an SDK mouse that forwards every button.
  static ScrcpyAppWindowOptions conduitDefault(String package) => ScrcpyAppWindowOptions(
        package: package,
        keyboard: ScrcpyKeyboardMode.uhid,
        mouse: ScrcpyMouseMode.sdk,
        mouseBind: '++++:bhsn',
        imePolicy: ScrcpyDisplayImePolicy.local,
      );

  ScrcpyAppWindowOptions withMouseBind(String? bind) => ScrcpyAppWindowOptions(
        package: package, width: width, height: height, dpi: dpi, renderDriver: _renderDriver, //
        keyboard: keyboard, mouse: mouse, mouseBind: bind, imePolicy: imePolicy,
      );

  List<Object?> get _props => [package, width, height, dpi, renderDriver, keyboard, mouse, mouseBind, imePolicy];

  @override
  bool operator ==(Object other) => other is ScrcpyAppWindowOptions && _listEq(other._props, _props);
  @override
  int get hashCode => Object.hashAll(_props);
}

/// Window titles of Conduit's own scrcpy windows. PC Mode and App Windows share the `Conduit · `
/// prefix so window-manager rules can match them.
abstract final class ConduitWindowTitle {
  static const prefix = 'Conduit · ';
  static const pcMode = '${prefix}PC Mode';

  /// The Mirror and Camera windows (same titles as the Mac).
  static const mirror = 'Conduit — Phone';
  static const camera = 'Conduit — Phone Camera';

  /// Longest app name kept, in characters; longer names end with `…`.
  static const maxNameCharacters = 64;

  /// Unicode scalars kept in the name, so the whole title stays within scrcpy's 128-scalar cap.
  static const maxNameScalars = 100;

  /// `Conduit · <name>`: control characters, bidi controls and invisible separators removed,
  /// whitespace runs collapsed to one space, trimmed and capped. An empty result falls back to
  /// `fallback` (the package name), then to `App`.
  static String appWindow({required String name, required String fallback}) =>
      prefix + (cleanName(name) ?? cleanName(fallback) ?? 'App');

  /// Unicode White_Space.
  static bool isWhitespace(int c) =>
      (c >= 0x09 && c <= 0x0D) ||
      c == 0x20 ||
      c == 0x85 ||
      c == 0xA0 ||
      c == 0x1680 ||
      (c >= 0x2000 && c <= 0x200A) ||
      c == 0x2028 ||
      c == 0x2029 ||
      c == 0x202F ||
      c == 0x205F ||
      c == 0x3000;

  /// Bidi embeddings, overrides and isolates, directional marks, invisible separators, control
  /// characters, lone surrogates, private use and noncharacters. Joiners (ZWJ, ZWNJ) are kept.
  static bool isDropped(int c) {
    switch (c) {
      case 0x061C || 0x200B || 0x200E || 0x200F || 0x2060 || 0xFEFF:
        return true;
    }
    if (c >= 0x202A && c <= 0x202E) return true;
    if (c >= 0x2066 && c <= 0x2069) return true;
    if (c < 0x20 || (c >= 0x7F && c <= 0x9F)) return true; // Cc
    if (c >= 0xD800 && c <= 0xDFFF) return true; // Cs
    if ((c >= 0xE000 && c <= 0xF8FF) || c >= 0xF0000) return true; // Co (planes 15-16)
    if ((c >= 0xFDD0 && c <= 0xFDEF) || (c & 0xFFFE) == 0xFFFE) return true; // noncharacters
    return false;
  }

  static String? cleanName(String raw) {
    final out = StringBuffer();
    var pendingSpace = false;
    var any = false;
    for (final r in raw.runes) {
      if (isWhitespace(r)) {
        pendingSpace = any;
        continue;
      }
      if (isDropped(r)) continue;
      if (pendingSpace) {
        out.write(' ');
        pendingSpace = false;
      }
      out.writeCharCode(r);
      any = true;
    }
    final cleaned = out.toString();
    if (cleaned.isEmpty) return null;
    final capped = StringBuffer();
    var count = 0;
    var scalars = 0;
    for (final ch in cleaned.characters) {
      final n = ch.runes.length;
      if (count >= maxNameCharacters || scalars + n > maxNameScalars) {
        return '${capped.toString().trim()}…';
      }
      capped.write(ch);
      count++;
      scalars += n;
    }
    return capped.toString();
  }
}

sealed class ScrcpyMode {
  const ScrcpyMode();
}

final class ScreenMode extends ScrcpyMode {
  const ScreenMode(this.options);
  final ScrcpyScreenOptions options;
  @override
  bool operator ==(Object other) => other is ScreenMode && other.options == options;
  @override
  int get hashCode => options.hashCode;
}

final class DesktopMode extends ScrcpyMode {
  const DesktopMode(this.options);
  final ScrcpyDesktopOptions options;
  @override
  bool operator ==(Object other) => other is DesktopMode && other.options == options;
  @override
  int get hashCode => options.hashCode;
}

final class CameraMode extends ScrcpyMode {
  const CameraMode(this.options);
  final ScrcpyCameraOptions options;
  @override
  bool operator ==(Object other) => other is CameraMode && other.options == options;
  @override
  int get hashCode => options.hashCode;
}

final class AppWindowMode extends ScrcpyMode {
  const AppWindowMode(this.options);
  final ScrcpyAppWindowOptions options;
  @override
  bool operator ==(Object other) => other is AppWindowMode && other.options == options;
  @override
  int get hashCode => options.hashCode;
}

/// Extra flags for a session that runs over Wi-Fi through the encrypted ADB bridge: a small jitter
/// buffer and a real HID keyboard. Null fields leave scrcpy's defaults.
class ScrcpyWifiTuning {
  const ScrcpyWifiTuning({this.keyboard, this.videoBufferMs, this.audioBufferMs});

  final ScrcpyKeyboardMode? keyboard;

  /// `--video-buffer` in ms.
  final int? videoBufferMs;

  /// `--audio-buffer` in ms (scrcpy's default is 50).
  final int? audioBufferMs;

  /// Defaults for the encrypted Wi-Fi bridge.
  static const bridge = ScrcpyWifiTuning(keyboard: ScrcpyKeyboardMode.uhid, videoBufferMs: 50, audioBufferMs: 80);

  @override
  bool operator ==(Object other) =>
      other is ScrcpyWifiTuning && other.keyboard == keyboard && other.videoBufferMs == videoBufferMs && other.audioBufferMs == audioBufferMs;
  @override
  int get hashCode => Object.hash(keyboard, videoBufferMs, audioBufferMs);
}

class ScrcpyConfig {
  const ScrcpyConfig({required this.mode, this.serial, this.windowTitle, this.wifiTuning});

  final ScrcpyMode mode;

  /// adb serial. The session manager always fills it in (the paired phone only).
  final String? serial;
  final String? windowTitle;

  /// Set for Wi-Fi bridge sessions; null on USB keeps the exact USB flags.
  final ScrcpyWifiTuning? wifiTuning;

  ScrcpyConfig copyWith({ScrcpyMode? mode, String? serial, String? windowTitle, ScrcpyWifiTuning? wifiTuning}) => ScrcpyConfig(
        mode: mode ?? this.mode,
        serial: serial ?? this.serial,
        windowTitle: windowTitle ?? this.windowTitle,
        wifiTuning: wifiTuning ?? this.wifiTuning,
      );

  /// The `--record` file of a screen or camera session, null when it does not record.
  String? get recordPath => switch (mode) {
        ScreenMode(:final options) => options.recordPath,
        CameraMode(:final options) => options.recordPath,
        DesktopMode() || AppWindowMode() => null,
      };

  /// Bridge defaults: the jitter buffer and HID keyboard, and a gentler picture on the default
  /// Balanced preset (1600 px, 6 Mbit/s). A preset or bit rate the user picked is kept as is. PC
  /// Mode is capped at 8 Mbit/s.
  ScrcpyConfig tunedForBridge() {
    var m = mode;
    switch (mode) {
      case ScreenMode(:final options) when options.isUntouchedBalanced:
        m = ScreenMode(options.applying(ScrcpyQualityPreset.wifi));
      case DesktopMode(:final options):
        final b = options.bitRate;
        m = DesktopMode(b != null && b > ScrcpyDesktopOptions.bridgeBitRate ? options.withBitRate(ScrcpyDesktopOptions.bridgeBitRate) : options);
      default:
        break;
    }
    return ScrcpyConfig(mode: m, serial: serial, windowTitle: windowTitle, wifiTuning: ScrcpyWifiTuning.bridge);
  }
}

/// Why a config was refused. `detail` names the field for `invalidValue`.
class ScrcpyConfigError implements Exception {
  const ScrcpyConfigError._(this.kind, [this.detail]);

  const ScrcpyConfigError.invalidPackage() : this._('invalidPackage');
  const ScrcpyConfigError.invalidSerial() : this._('invalidSerial');
  const ScrcpyConfigError.invalidOrientation() : this._('invalidOrientation');
  const ScrcpyConfigError.invalidValue(String what) : this._('invalidValue', what);

  final String kind;
  final String? detail;

  @override
  bool operator ==(Object other) => other is ScrcpyConfigError && other.kind == kind && other.detail == detail;
  @override
  int get hashCode => Object.hash(kind, detail);

  @override
  String toString() => detail == null ? kind : '$kind($detail)';
}

bool _listEq(List<Object?> a, List<Object?> b) {
  if (a.length != b.length) return false;
  for (var i = 0; i < a.length; i++) {
    if (a[i] != b[i]) return false;
  }
  return true;
}
