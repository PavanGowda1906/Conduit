import 'package:conduit_windows/pcmode/phone_quick_actions.dart';
import 'package:conduit_windows/pcmode/phone_system_controls.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  group('phoneHotspotState', () {
    test('unknown gateways is unknown', () {
      expect(phoneHotspotState(wifiRouteHost: null, gateways: null, phoneAddresses: ['192.168.43.1']), isNull);
    });

    test('no Wi-Fi gateway is not the hotspot', () {
      expect(phoneHotspotState(wifiRouteHost: null, gateways: const []), isFalse);
    });

    test('Wi-Fi route to the gateway is the hotspot', () {
      expect(phoneHotspotState(wifiRouteHost: '192.168.43.1', gateways: ['192.168.43.1']), isTrue);
    });

    test('USB with unknown phone addresses stays unknown, never false', () {
      expect(phoneHotspotState(wifiRouteHost: null, gateways: ['192.168.43.1']), isNull);
      expect(phoneHotspotState(wifiRouteHost: null, gateways: ['192.168.43.1'], phoneAddresses: const []), isNull);
    });

    test('USB with the phone as gateway is the hotspot', () {
      expect(phoneHotspotState(wifiRouteHost: null, gateways: ['192.168.43.1'], phoneAddresses: ['192.168.42.129', '192.168.43.1']), isTrue);
    });

    test('router network with known phone addresses is not the hotspot', () {
      expect(phoneHotspotState(wifiRouteHost: '172.18.4.54', gateways: ['172.18.0.1'], phoneAddresses: ['172.18.4.54']), isFalse);
    });

    test('refusal follows the state', () {
      expect(hotspotRefusal(PhoneSystemToggle.wifi, turningOn: false, onHotspot: null), isNotNull);
      expect(hotspotRefusal(PhoneSystemToggle.airplane, turningOn: true, onHotspot: true), isNotNull);
      expect(hotspotRefusal(PhoneSystemToggle.wifi, turningOn: true, onHotspot: false), isNull);
    });
  });

  test('parses ip -4 -o addr show', () {
    const out = '1: lo    inet 127.0.0.1/8 scope host lo\\       valid_lft forever\n'
        '27: ap0    inet 192.168.43.1/24 brd 192.168.43.255 scope global ap0\\       valid_lft forever\n'
        '31: rndis0    inet 192.168.42.129/24 brd 192.168.42.255 scope global rndis0\n';
    expect(parseIpv4Addresses(out), ['192.168.43.1', '192.168.42.129']);
    expect(parseIpv4Addresses(''), isEmpty);
  });
}
