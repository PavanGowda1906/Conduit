// Port of TelemetryStore.swift: battery, Now Playing (with the artwork rules), call, ring.
// Media metadata stays in memory only.

import 'dart:async';

import 'package:flutter/foundation.dart';

import '../src/rust/api/device.dart' as dev;
import '../src/rust/api/types.dart';

class TelemetryStore extends ChangeNotifier {
  dev.Battery? battery;
  dev.Media? media;
  dev.Call? call;
  bool isRingingPhone = false;
  dev.PhoneTheme? phoneTheme;
  Uint8List? artwork;
  String? lastError;

  StreamSubscription<dev.TelemetryEvent>? _sub;
  String? _artworkTrack;
  final Set<String> _artworkRequested = {};
  Timer? _artworkTimer;

  static String _trackKey(dev.Media m) => [m.package, m.title, m.artist, m.album].join('␟');

  void attach() {
    _sub?.cancel();
    try {
      _sub = dev.watchTelemetry().listen(_handle);
    } on BridgeError {
      // No client yet.
    }
  }

  void _handle(dev.TelemetryEvent e) {
    switch (e.kind) {
      case dev.TelemetryKind.snapshot:
        final s = e.snapshot!;
        battery = s.battery;
        call = s.call;
        isRingingPhone = s.isRingingPhone;
        _applyMedia(s.media);
      case dev.TelemetryKind.battery:
        battery = e.battery;
      case dev.TelemetryKind.media:
        _applyMedia(e.media!);
      case dev.TelemetryKind.call:
        call = e.call;
      case dev.TelemetryKind.ring:
        isRingingPhone = e.isRinging;
      case dev.TelemetryKind.player:
        return; // Shown by the new UI only.
      case dev.TelemetryKind.theme:
        phoneTheme = e.theme;
      case dev.TelemetryKind.offline:
        battery = null;
        media = null;
        call = null;
        isRingingPhone = false;
        phoneTheme = null;
        artwork = null;
        _artworkTrack = null;
    }
    notifyListeners();
  }

  /// Keeps the previous artwork for the same track; a new track without art fetches it once
  /// after 300 ms (live pushes never carry artwork).
  void _applyMedia(dev.Media m) {
    media = m;
    if (!m.available) {
      artwork = null;
      _artworkTrack = null;
      return;
    }
    final key = _trackKey(m);
    if (m.artworkJpeg != null) {
      artwork = Uint8List.fromList(m.artworkJpeg!);
      _artworkTrack = key;
      return;
    }
    if (key != _artworkTrack) {
      artwork = null;
      _artworkTrack = key;
      if (!_artworkRequested.contains(key)) {
        _artworkTimer?.cancel();
        _artworkTimer = Timer(const Duration(milliseconds: 300), () => refreshWithArtwork(key));
      }
    }
  }

  Future<void> refreshWithArtwork([String? forTrack]) async {
    final key = forTrack ?? (media == null ? null : _trackKey(media!));
    if (key == null) return;
    _artworkRequested.add(key);
    try {
      final t = await dev.getTelemetry(includeArtwork: true);
      if (t.media.available && _trackKey(t.media) == key && t.media.artworkJpeg != null) {
        artwork = Uint8List.fromList(t.media.artworkJpeg!);
        notifyListeners();
      }
    } on BridgeError {
      // Artwork is best effort.
    }
  }

  Future<String?> mediaCommand(dev.MediaCommand c) => _run(() => dev.mediaControl(command: c));
  Future<String?> playPause() => mediaCommand(media?.isPlaying == true ? dev.MediaCommand.pause : dev.MediaCommand.play);
  Future<String?> answerCall() => _run(() => dev.callControl(answer: true));
  Future<String?> endCall() => _run(() => dev.callControl(answer: false));

  Future<String?> toggleRing() => _run(() async {
        if (isRingingPhone) {
          await dev.ringStop();
        } else {
          await dev.ringStart(durationMs: 30000);
        }
      });

  Future<String?> _run(Future<void> Function() op) async {
    try {
      await op();
      lastError = null;
      return null;
    } on BridgeError catch (e) {
      lastError = switch (e.kind) {
        ErrorKind.remote when e.status == 404 => 'No active media',
        ErrorKind.remote when e.status == 503 => 'Notification access is off',
        ErrorKind.notConnected => 'Phone not connected',
        _ => e.message,
      };
      notifyListeners();
      return lastError;
    }
  }

  /// "88%", source label and temperature for the Home hero.
  String? get chargeLabel {
    final b = battery;
    if (b == null || !b.isCharging) return null;
    return switch (b.chargeSource) {
      dev.ChargeSource.ac => 'AC',
      dev.ChargeSource.usb => 'USB',
      dev.ChargeSource.wireless => 'Wireless',
      dev.ChargeSource.none => null,
    };
  }

  @override
  void dispose() {
    _sub?.cancel();
    _artworkTimer?.cancel();
    super.dispose();
  }
}
