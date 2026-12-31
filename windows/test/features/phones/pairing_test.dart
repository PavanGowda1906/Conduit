import 'package:conduit_windows/bridge/conduit_api.dart';
import 'package:conduit_windows/bridge/fake_conduit_api.dart';
import 'package:conduit_windows/shell/sections.dart';
import 'package:flutter/widgets.dart' hide ClipboardStatus;
import 'package:flutter_test/flutter_test.dart';
import 'package:qr_flutter/qr_flutter.dart';

import '../../support/harness.dart';
import 'phones_support.dart';

final _field = find.byKey(const Key('pairing-code-field'));
final _panel = find.byKey(const Key('pairing-panel'));

Future<AppHarness> _startCode(WidgetTester t, {String scenario = 'pairingCode'}) async {
  final h = await openPhones(t, scenario: scenario);
  await tapText(t, 'Pair with a code');
  return h;
}

void main() {
  group('code pairing', () {
    testWidgets('right code: SAS to compare, then paired and in the roster', (t) async {
      final h = await _startCode(t);
      expect(_panel, findsOneWidget);
      expect(find.text('Expires in 2:00'), findsOneWidget);
      await t.enterText(_field, FakeConduitApi.pairingCode);
      await tapText(t, 'Pair');
      expect(find.text('Check the security code'), findsOneWidget);
      expect(find.text('135 790'), findsOneWidget);
      await advance(t, h, const Duration(seconds: 1));
      expect(find.text('Paired with Demo Phone'), findsOneWidget);
      await tapText(t, 'Done');
      expect(_panel, findsNothing);
      expect(find.text('Paired phones'), findsOneWidget);
      expect((await h.api.phoneRoster()).phones, hasLength(1));
    });

    testWidgets('wrong code fails with the pairingFailed copy and can start again', (t) async {
      final h = await _startCode(t);
      await t.enterText(_field, '111111');
      await tapText(t, 'Pair');
      expect(find.text('Pairing failed'), findsOneWidget);
      expect(find.text('Check the code on the phone and try again.'), findsOneWidget);
      await tapText(t, 'Start again');
      expect(_field, findsOneWidget);
      expect(h.api.calls.where((c) => c == 'startCodePairing'), hasLength(2));
      expect((await h.api.phoneRoster()).phones, isEmpty);
    });

    testWidgets('only digits are typed; fewer than six never reach the host', (t) async {
      final h = await _startCode(t);
      await t.enterText(_field, '12ab');
      await t.pump();
      expect(t.widget<EditableText>(find.descendant(of: _field, matching: find.byType(EditableText))).controller.text, '12');
      await tapText(t, 'Pair');
      expect(find.byKey(const Key('pairing-input-error')), findsOneWidget);
      expect(h.api.calls, isNot(contains('submitPairingCode')));
    });

    testWidgets('the host refusing the value shows the input hint', (t) async {
      final h = await _startCode(t);
      h.api.failNext('submitPairingCode', FailureCode.invalidArgument);
      await t.enterText(_field, '123456');
      await tapText(t, 'Pair');
      expect(find.text('Enter all 6 digits the phone shows.'), findsOneWidget);
    });

    testWidgets('expires after two minutes', (t) async {
      final h = await _startCode(t);
      await advance(t, h, const Duration(seconds: 60));
      expect(find.text('Expires in 1:00'), findsOneWidget);
      await advance(t, h, const Duration(seconds: 61));
      expect(find.text('The code expired'), findsOneWidget);
      expect(find.text('Start pairing again and finish within two minutes.'), findsOneWidget);
      expect(_field, findsNothing);
    });

    testWidgets('cancel ends the attempt on the host and closes the panel', (t) async {
      final h = await _startCode(t);
      await t.enterText(_field, '24');
      await tapText(t, 'Cancel');
      expect(_panel, findsNothing);
      expect(h.api.calls, contains('cancelPairing'));
      expect(find.text('Pair with a code'), findsOneWidget);
    });

    testWidgets('no phone on USB: plain failure copy with Try again', (t) async {
      await _startCode(t, scenario: 'disconnected');
      expect(find.text('The phone is not connected'), findsOneWidget);
      expect(find.text('Try again'), findsOneWidget);
    });

    testWidgets('leaving Settings cancels a live attempt', (t) async {
      final h = await _startCode(t);
      h.shell(t).go(ShellSection.home);
      await settle(t);
      expect(h.api.calls, contains('cancelPairing'));
    });
  });

  group('QR pairing', () {
    testWidgets('renders the payload, counts down and completes when the phone scans', (t) async {
      final h = await openPhones(t, scenario: 'pairingQr');
      await tapText(t, 'Pair with a QR code');
      expect(find.byType(QrImageView), findsOneWidget);
      expect(find.text('Expires in 2:00'), findsOneWidget);
      await advance(t, h, const Duration(seconds: 2));
      expect(find.text('Expires in 1:58'), findsOneWidget);
      await advance(t, h, const Duration(seconds: 3));
      expect(find.text('Paired with your phone'), findsOneWidget);
      expect((await h.api.phoneRoster()).phones, hasLength(1));
    });

    testWidgets('cancel', (t) async {
      final h = await openPhones(t, scenario: 'pairingQr');
      await tapText(t, 'Pair with a QR code');
      await tapText(t, 'Cancel');
      expect(find.byType(QrImageView), findsNothing);
      expect(h.api.calls, contains('cancelPairing'));
      await advance(t, h, const Duration(seconds: 6));
      expect((await h.api.phoneRoster()).phones, isEmpty);
    });

    testWidgets('a start failure shows its copy', (t) async {
      await openPhones(t, scenario: 'pairingQr', before: (h) => h.api.failNext('startQrPairing', FailureCode.pairingTimeout));
      await tapText(t, 'Pair with a QR code');
      expect(find.text('Pairing took too long'), findsOneWidget);
    });
  });
}
