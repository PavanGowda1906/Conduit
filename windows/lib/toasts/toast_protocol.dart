// Messages between the app and its toast-host process (JSON lines over the child's stdin/stdout;
// in memory only, never written to disk or logged).

import 'dart:convert';

import 'package:flutter/painting.dart';

import '../src/rust/api/notifications.dart' as rn;
import '../theme/palette.dart';

Map<String, dynamic> notifToJson(rn.Notif n) => {
      'key': n.key,
      'package': n.package,
      'appLabel': n.appLabel,
      'postTimeMs': n.postTimeMs,
      'isOngoing': n.isOngoing,
      'isSilent': n.isSilent,
      'isSensitive': n.isSensitive,
      'redacted': n.redacted,
      'title': n.title,
      'text': n.text,
      'otp': n.otp,
      'actions': [for (final a in n.actions) {'index': a.index, 'title': a.title, 'hasReply': a.hasReply}],
    };

/// The toast host's view of a notification (no Rust types in that process).
class ToastItem {
  ToastItem.fromJson(Map<String, dynamic> j)
      : key = j['key'] as String,
        package = j['package'] as String,
        appLabel = j['appLabel'] as String,
        redacted = j['redacted'] as bool,
        title = j['title'] as String,
        text = j['text'] as String,
        otp = j['otp'] as String?,
        actions = [
          for (final a in (j['actions'] as List).cast<Map<String, dynamic>>())
            (index: a['index'] as int, title: a['title'] as String, hasReply: a['hasReply'] as bool),
        ];

  final String key;
  final String package;
  final String appLabel;
  final bool redacted;
  final String title;
  final String text;
  final String? otp;
  final List<({int index, String title, bool hasReply})> actions;
}

Map<String, dynamic> paletteToJson(PixelPalette p) => {
      'isDark': p.isDark,
      'seedHex': p.seedHex,
      for (final e in _roles(p).entries) e.key: e.value.toARGB32(),
    };

Map<String, Color> _roles(PixelPalette p) => {
      'surface': p.surface,
      'surfaceContainerLowest': p.surfaceContainerLowest,
      'surfaceContainerLow': p.surfaceContainerLow,
      'surfaceContainer': p.surfaceContainer,
      'surfaceContainerHigh': p.surfaceContainerHigh,
      'surfaceContainerHighest': p.surfaceContainerHighest,
      'primary': p.primary,
      'onPrimary': p.onPrimary,
      'primaryContainer': p.primaryContainer,
      'onPrimaryContainer': p.onPrimaryContainer,
      'secondaryContainer': p.secondaryContainer,
      'onSecondaryContainer': p.onSecondaryContainer,
      'onSurface': p.onSurface,
      'onSurfaceVariant': p.onSurfaceVariant,
      'outline': p.outline,
      'outlineVariant': p.outlineVariant,
      'error': p.error,
      'errorContainer': p.errorContainer,
      'onErrorContainer': p.onErrorContainer,
    };

PixelPalette paletteFromJson(Map<String, dynamic> j) {
  Color c(String k) => Color(j[k] as int);
  return PixelPalette(
    isDark: j['isDark'] as bool,
    seedHex: j['seedHex'] as String,
    surface: c('surface'),
    surfaceContainerLowest: c('surfaceContainerLowest'),
    surfaceContainerLow: c('surfaceContainerLow'),
    surfaceContainer: c('surfaceContainer'),
    surfaceContainerHigh: c('surfaceContainerHigh'),
    surfaceContainerHighest: c('surfaceContainerHighest'),
    primary: c('primary'),
    onPrimary: c('onPrimary'),
    primaryContainer: c('primaryContainer'),
    onPrimaryContainer: c('onPrimaryContainer'),
    secondaryContainer: c('secondaryContainer'),
    onSecondaryContainer: c('onSecondaryContainer'),
    onSurface: c('onSurface'),
    onSurfaceVariant: c('onSurfaceVariant'),
    outline: c('outline'),
    outlineVariant: c('outlineVariant'),
    error: c('error'),
    errorContainer: c('errorContainer'),
    onErrorContainer: c('onErrorContainer'),
  );
}

String encodeLine(Map<String, dynamic> m) => '${jsonEncode(m)}\n';
