// The One Conduit flow: Home, Files, Apps, Alerts, Mirror & Camera, Activity in the floating pill, and
// Settings on its own page. Ctrl+1..6 go to the pill sections in order; Ctrl+, opens Settings.

enum ShellSection {
  home('Home', 'home'),
  files('Files', 'folder'),
  apps('Apps', 'apps'),
  alerts('Alerts', 'notifications'),
  mirror('Mirror & Camera', 'screen_share'),
  activity('Activity', 'history'),
  settings('Settings', 'settings');

  const ShellSection(this.label, this.icon);

  final String label;

  /// Material Symbols name (theme/pixel_icon_codepoints.dart).
  final String icon;

  /// Sections in the pill (Settings sits after them, apart).
  static const pill = [home, files, apps, alerts, mirror, activity];

  /// Ctrl+N for pill sections (1-based), null for Settings.
  int? get shortcutNumber => index < pill.length ? index + 1 : null;

  /// Deep link / tray / jump list ids: `conduit://open/<id>` and command ids `open.<id>`.
  String get id => name;

  static ShellSection? byId(String id) {
    for (final s in values) {
      if (s.id == id) return s;
    }
    return null;
  }
}
