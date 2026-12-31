// Port of PhoneStreamRoute (Helpers/AnnexB.swift) without the Wi-Fi H.264 fallback, which this
// port does not have: scrcpy over USB, stock scrcpy through the encrypted Wi-Fi bridge, or nothing.

sealed class PhoneStreamRoute {
  const PhoneStreamRoute();

  /// scrcpy over adb (USB attached).
  static const usbScrcpy = UsbScrcpyRoute();

  /// Stock scrcpy over Wi-Fi through the encrypted ADB bridge.
  static const bridgeScrcpy = BridgeScrcpyRoute();

  static PhoneStreamRoute choose({
    required bool tunnelActive,
    required bool wifiRoute,
    required bool usbAdbAttached,
    required bool scrcpyAvailable,
    bool bridgeReady = false,
  }) {
    if (usbAdbAttached || (tunnelActive && !wifiRoute)) {
      return scrcpyAvailable ? usbScrcpy : const UnavailableRoute('scrcpy missing');
    }
    if (tunnelActive && wifiRoute && bridgeReady && scrcpyAvailable) return bridgeScrcpy;
    if (tunnelActive && wifiRoute) return const UnavailableRoute('Arm Wireless scrcpy, or connect a cable');
    return const UnavailableRoute('Connect your phone');
  }

  bool get isScrcpy => this is UsbScrcpyRoute || this is BridgeScrcpyRoute;

  String get subtitle => switch (this) {
        UsbScrcpyRoute() => 'USB scrcpy',
        BridgeScrcpyRoute() => 'Encrypted Wi-Fi scrcpy',
        UnavailableRoute(:final reason) => reason,
      };
}

final class UsbScrcpyRoute extends PhoneStreamRoute {
  const UsbScrcpyRoute();
  @override
  bool operator ==(Object other) => other is UsbScrcpyRoute;
  @override
  int get hashCode => 1;
}

final class BridgeScrcpyRoute extends PhoneStreamRoute {
  const BridgeScrcpyRoute();
  @override
  bool operator ==(Object other) => other is BridgeScrcpyRoute;
  @override
  int get hashCode => 2;
}

final class UnavailableRoute extends PhoneStreamRoute {
  const UnavailableRoute(this.reason);
  final String reason;
  @override
  bool operator ==(Object other) => other is UnavailableRoute && other.reason == reason;
  @override
  int get hashCode => reason.hashCode;
}
