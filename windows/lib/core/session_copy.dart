// Honest words for the connection state (never "Wi-Fi ready" while on USB, never "connected" while backing off).

import '../bridge/models.dart';

enum SessionTone { good, working, warning, off }

class SessionCopy {
  const SessionCopy(this.title, this.detail, this.tone, this.icon);

  final String title;
  final String detail;
  final SessionTone tone;

  /// Material Symbols name.
  final String icon;
}

SessionCopy sessionCopy(SessionSnapshot? s, {bool paired = true}) {
  if (s == null) return const SessionCopy('Starting…', 'Reading the connection state.', SessionTone.working, 'sync_alt');
  if (!paired) return const SessionCopy('No phone paired', 'Pair a phone to get started.', SessionTone.off, 'mobile_off');
  switch (s.phase) {
    case SessionPhase.connected:
      return switch (s.route) {
        ConnectionRoute.usb => const SessionCopy('Connected over USB', 'Encrypted tunnel through the USB cable.', SessionTone.good, 'usb'),
        ConnectionRoute.wifiDirect || ConnectionRoute.wifiLan =>
          SessionCopy('Connected over Wi-Fi', s.lanLocalAddress == null ? 'Encrypted tunnel on the local network.' : 'Encrypted tunnel on the local network (this PC: ${s.lanLocalAddress}).', SessionTone.good, 'wifi'),
        ConnectionRoute.wifiUpstream => const SessionCopy('Connected over Wi-Fi', 'Through a router hop; encrypted end to end.', SessionTone.good, 'wifi'),
        ConnectionRoute.wifiBle => const SessionCopy('Connected over Wi-Fi', 'Found over Bluetooth, connected on Wi-Fi.', SessionTone.good, 'bluetooth'),
        _ => const SessionCopy('Connected', 'Encrypted tunnel to the phone.', SessionTone.good, 'link'),
      };
    case SessionPhase.connecting:
      return const SessionCopy('Connecting…', 'Opening the encrypted tunnel.', SessionTone.working, 'sync_alt');
    case SessionPhase.hold:
      return const SessionCopy('Route held', 'Staying on the current route until you release it.', SessionTone.warning, 'lock');
    case SessionPhase.backoff:
      return SessionCopy(
        'Phone not reachable',
        s.usbPresent ? 'The cable is in, but the phone did not answer. Unlock it and check USB debugging.' : 'Plug in the USB cable, or put the phone and this PC on the same Wi-Fi.',
        SessionTone.warning,
        'link_off',
      );
    case SessionPhase.idle:
      if (s.route == ConnectionRoute.searching) {
        return SessionCopy(s.usbPresent ? 'Phone on USB' : 'Looking for the phone…', s.usbPresent ? 'Waiting for the phone to answer.' : 'Searching over USB and Wi-Fi.', SessionTone.working, 'search');
      }
      return const SessionCopy('Disconnected', 'Connect to use alerts, files and mirroring.', SessionTone.off, 'link_off');
  }
}

/// "12.4 GB", "980 MB", "3 KB".
String formatBytes(int? bytes) {
  if (bytes == null) return '–';
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  var v = bytes.toDouble();
  var i = 0;
  while (v >= 1000 && i < units.length - 1) {
    v /= 1000;
    i++;
  }
  return i == 0 ? '$bytes B' : '${v >= 100 ? v.toStringAsFixed(0) : v.toStringAsFixed(1)} ${units[i]}';
}

/// "just now", "5 min ago", "3 h ago", "2 d ago".
String timeAgo(DateTime t, DateTime now) {
  final d = now.difference(t);
  if (d.inSeconds < 60) return 'just now';
  if (d.inMinutes < 60) return '${d.inMinutes} min ago';
  if (d.inHours < 24) return '${d.inHours} h ago';
  return '${d.inDays} d ago';
}
