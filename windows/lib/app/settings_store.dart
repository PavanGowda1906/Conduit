import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart';

import '../src/rust/api/prefs.dart' as prefs;

/// Non-sensitive preferences (the Mac app's UserDefaults keys, same names and defaults).
class SettingsStore extends ChangeNotifier {
  SettingsStore() {
    try {
      final decoded = jsonDecode(prefs.loadPrefs());
      if (decoded is Map<String, dynamic>) _values.addAll(decoded);
    } catch (_) {
      // Unreadable prefs fall back to defaults.
    }
  }

  final Map<String, dynamic> _values = {};
  Timer? _saveTimer;

  T _get<T>(String key, T fallback) {
    final v = _values[key];
    return v is T ? v : fallback;
  }

  void _set(String key, Object? value) {
    if (_values[key] == value) return;
    if (value == null) {
      _values.remove(key);
    } else {
      _values[key] = value;
    }
    notifyListeners();
    _saveTimer?.cancel();
    _saveTimer = Timer(const Duration(milliseconds: 300), () => prefs.savePrefs(json: jsonEncode(_values)));
  }

  // Connection
  String get transportMode => _get('conduit.transportMode', 'auto');
  set transportMode(String v) => _set('conduit.transportMode', v);

  // Notifications
  bool get floatingAlertsEnabled => _get('floatingAlertsEnabled', true);
  set floatingAlertsEnabled(bool v) => _set('floatingAlertsEnabled', v);
  bool get hideSensitiveApps => _get('hideSensitiveApps', true);
  set hideSensitiveApps(bool v) => _set('hideSensitiveApps', v);

  // Clipboard / handoff
  bool get clipboardAutoSync => _get('clipboardAutoSync', false);
  set clipboardAutoSync(bool v) => _set('clipboardAutoSync', v);
  bool get screenshotHandoffEnabled => _get('screenshotHandoffEnabled', false);
  set screenshotHandoffEnabled(bool v) => _set('screenshotHandoffEnabled', v);
  bool get screenshotAutoCopyEnabled => _get('screenshotAutoCopyEnabled', false);
  set screenshotAutoCopyEnabled(bool v) => _set('screenshotAutoCopyEnabled', v);

  // Theme
  String get appearance => _get('pixelAppearancePreference', 'dark');
  set appearance(String v) => _set('pixelAppearancePreference', v);
  String get staticTheme => _get('pixelThemeStatic', 'monet:pixel_blue');
  set staticTheme(String v) => _set('pixelThemeStatic', v);
  String get dynamicSource => _get('pixelThemeDynamicSource', 'off');
  set dynamicSource(String v) => _set('pixelThemeDynamicSource', v);
  String get themeAccent => _get('pixelThemeAccent', 'auto');
  set themeAccent(String v) => _set('pixelThemeAccent', v);
  List<int> get lastPhoneTones => (_values['pixelThemeLastPhoneTones'] as List?)?.whereType<int>().toList() ?? const [];
  set lastPhoneTones(List<int> v) => _set('pixelThemeLastPhoneTones', v);

  // PC Mode
  bool get pcModeMoveAppsToPhone => _get('conduit.pcMode.moveAppsToPhone', false);
  set pcModeMoveAppsToPhone(bool v) => _set('conduit.pcMode.moveAppsToPhone', v);
  String get pcModeRightClick => _get('conduit.pcMode.rightClick', 'contextMenu');
  set pcModeRightClick(String v) => _set('conduit.pcMode.rightClick', v);

  // Wireless scrcpy

  /// Generic access for feature-specific keys (mirror presets, shortcuts...).
  T value<T>(String key, T fallback) => _get(key, fallback);
  void setValue(String key, Object? v) => _set(key, v);

  @override
  void dispose() {
    _saveTimer?.cancel();
    prefs.savePrefs(json: jsonEncode(_values));
    super.dispose();
  }
}
