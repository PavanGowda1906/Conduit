// Port of Helpers/PcModeTrayCore.swift and Helpers/AppDrawerCore.swift: the bell's unread count,
// the tray's short status strings, App Drawer search, filters and geometry. No I/O.

import 'phone_tasks.dart';

/// Which phone notifications the user has not looked at yet. Memory only: a notification counts as
/// seen once the notifications popover was open while it was active, and becomes unread again when
/// the app posts a newer version under the same key.
class NotificationUnread {
  /// Notification key -> the post time that was on screen when it was seen.
  Map<String, int> get seen => Map.unmodifiable(_seen);
  Map<String, int> _seen = {};

  /// `active`: key -> post time (ms) of every active notification that is not ongoing. Keys that
  /// are gone are forgotten; while `viewing`, every active notification counts as seen. Returns
  /// the unread count.
  int update(Map<String, int> active, {required bool viewing}) {
    _seen = {for (final e in _seen.entries) if (active.containsKey(e.key)) e.key: e.value};
    if (viewing) {
      _seen.addAll(active);
      return 0;
    }
    var count = 0;
    for (final e in active.entries) {
      final at = _seen[e.key];
      if (at == null || at < e.value) count++;
    }
    return count;
  }

  void reset() => _seen = {};
}

abstract final class PcModeTrayText {
  /// The bell badge: `1` ... `99`, then `99+`; null when there is nothing unread.
  static String? badge(int count) {
    if (count <= 0) return null;
    return count > 99 ? '99+' : '$count';
  }

  /// Quick Settings header line, e.g. `USB · 60 Hz · 82%`. Unknown parts are left out.
  static String statusLine({String? route, int? refreshRate, int? batteryPercent}) {
    final parts = <String>[];
    if (route != null && route.isNotEmpty) parts.add(route);
    if (refreshRate != null && refreshRate > 0) parts.add('$refreshRate Hz');
    if (batteryPercent != null && batteryPercent >= 0 && batteryPercent <= 100) parts.add('$batteryPercent%');
    return parts.join(' · ');
  }

  /// `Display #42 · 2928 × 1744`.
  static String displayLine({required int id, required int width, required int height}) => 'Display #$id · $width × $height';

  /// Material Symbols battery glyph: the charging glyph while charging, an alert at 5% or less,
  /// otherwise 0 to 6 bars, full from 95%.
  static String batteryIconName({required int percent, required bool charging}) {
    if (charging) return 'battery_charging_full';
    final p = percent.clamp(0, 100);
    if (p <= 5) return 'battery_alert';
    if (p >= 95) return 'battery_full';
    return 'battery_${p * 7 ~/ 100}_bar';
  }

  /// How full the volume bar is, 0...1.
  static double volumeFraction(MediaVolume v) {
    final span = v.max - v.min;
    if (span <= 0) return 0;
    return (v.level.clamp(v.min, v.max) - v.min) / span;
  }

  /// `7/15`.
  static String volumeLabel(MediaVolume v) => '${v.level}/${v.max}';

  /// The level one volume key press is expected to reach (shown until the phone reports back).
  static MediaVolume stepped(MediaVolume v, {required bool up}) =>
      MediaVolume(level: (v.level + (up ? 1 : -1)).clamp(v.min, v.max), min: v.min, max: v.max);
}

/// App Drawer search. A query matches an app when each of its words appears in the app's label or
/// package name, ignoring case, diacritics and character width ("cafe" finds "Café", "maps" finds
/// `com.google.android.apps.maps`). An empty query matches every app.
abstract final class AppDrawerSearch {
  static String fold(String text) {
    final out = StringBuffer();
    for (final r in text.toLowerCase().runes) {
      out.write(_foldRune(r));
    }
    return out.toString();
  }

  /// Precomputed search key of one app, so filtering never folds the same label twice.
  static String key({required String label, required String package}) => '${fold(label)}\n${fold(package)}';

  /// The query's folded words.
  static List<String> terms(String query) => fold(query).split(RegExp(r'\s+')).where((t) => t.isNotEmpty).toList();

  static bool matchesTerms(List<String> terms, String key) => terms.every(key.contains);

  static bool matches({required String query, required String label, required String package}) =>
      matchesTerms(terms(query), key(label: label, package: package));

  /// Full-width ASCII to ASCII, then Latin letters with diacritics to their base letter, combining
  /// marks dropped (a hand-rolled `.diacriticInsensitive, .widthInsensitive` fold).
  static String _foldRune(int r) {
    if (r >= 0xFF01 && r <= 0xFF5E) return String.fromCharCode(r - 0xFEE0).toLowerCase();
    if (r == 0x3000) return ' ';
    if (r >= 0x0300 && r <= 0x036F) return '';
    final base = _latin[r];
    if (base != null) return base;
    return String.fromCharCode(r);
  }

  static final Map<int, String> _latin = () {
    const groups = {
      'a': 'àáâãäåāăąǎǟǡǻȁȃȧ',
      'c': 'çćĉċč',
      'd': 'ďđ',
      'e': 'èéêëēĕėęěȅȇȩ',
      'g': 'ĝğġģǧǵ',
      'h': 'ĥħȟ',
      'i': 'ìíîïĩīĭįıǐȉȋ',
      'j': 'ĵǰ',
      'k': 'ķǩ',
      'l': 'ĺļľŀł',
      'n': 'ñńņňŉǹ',
      'o': 'òóôõöøōŏőơǒǫǭǿȍȏȫȭȯȱ',
      'r': 'ŕŗřȑȓ',
      's': 'śŝşšșß',
      't': 'ţťŧț',
      'u': 'ùúûüũūŭůűųưǔǖǘǚǜȕȗ',
      'w': 'ŵ',
      'y': 'ýÿŷȳ',
      'z': 'źżžƶ',
      'ae': 'æǣǽ',
      'oe': 'œ',
    };
    final m = <int, String>{};
    groups.forEach((base, chars) {
      for (final r in chars.runes) {
        m[r] = base == 's' && r == 0xDF ? 'ss' : base;
      }
    });
    return m;
  }();
}

/// App Drawer filter chips. `all` lists every launchable app, user and system.
enum AppDrawerFilter {
  all('All'),
  pinned('Pinned'),
  system('System');

  const AppDrawerFilter(this.title);
  final String title;

  bool includes({required bool isPinned, required bool isSystem}) => switch (this) {
        all => true,
        pinned => isPinned,
        system => isSystem,
      };
}

/// Size of the App Drawer centred over the PC Mode window, in logical px.
abstract final class AppDrawerGeometry {
  static const maxWidth = 1040.0, maxHeight = 680.0;

  /// Smallest drawer that still shows a header and a few rows (never larger than the area).
  static const minWidth = 480.0, minHeight = 360.0;
  static const widthFraction = 0.8, heightFraction = 0.75;

  /// 80% of the area's width up to 1040 and 75% of its height up to 680, in whole px.
  static ({double width, double height}) size(double areaWidth, double areaHeight) {
    double side(double length, double fraction, double cap, double floor) {
      final l = length < 0 ? 0.0 : length;
      final wanted = (l * fraction) < cap ? l * fraction : cap;
      final minimum = floor < l ? floor : l;
      return (wanted > minimum ? wanted : minimum).floorToDouble();
    }

    return (width: side(areaWidth, widthFraction, maxWidth, minWidth), height: side(areaHeight, heightFraction, maxHeight, minHeight));
  }
}
