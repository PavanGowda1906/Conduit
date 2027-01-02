import 'package:conduit_windows/bridge/conduit_api.dart';
import 'package:conduit_windows/bridge/fake_conduit_api.dart';
import 'package:conduit_windows/features/phones/phones_common.dart';
import 'package:conduit_windows/shell/sections.dart';
import 'package:flutter/widgets.dart' hide ClipboardStatus;
import 'package:flutter_test/flutter_test.dart';
import 'package:qr_flutter/qr_flutter.dart';

import '../../support/harness.dart';
import 'phones_support.dart';

final _field = find.byKey(const Key('pairing-link-field'));
final _panel = find.byKey(const Key('pairing-panel'));

Future<AppHarness> _startLink(WidgetTester t, {String scenario = 'pairingCode'}) async {
  final h = await openPhones(t, scenario: scenario);
  await tapText(t, 'Pair with a code');
  return h;
}

/// Pastes [link] and goes on to "Pair with this phone?".
Future<AppHarness> _ask(WidgetTester t, {String link = FakeConduitApi.pairingLink}) async {
  final h = await _startLink(t);
  await t.enterText(_field, link);
  await tapText(t, 'Continue');
  return h;
}

Future<AppHarness> _codes(WidgetTester t) async {
  final h = await _ask(t);
  await tapText(t, 'Pair');
  return h;
}

Future<int> _phones(AppHarness h) async => (await h.api.phoneRoster()).phones.length;

void main() {
  group('pairing with the link', () {
    testWidgets('link, question with the name and the warning, codes, then paired', (t) async {
      final h = await _ask(t);
      expect(find.text('Pair with this phone?'), findsOneWidget);
      expect(find.text('Demo Phone'), findsOneWidget);
      expect(find.text(replaceWarning), findsOneWidget);
      expect(h.api.calls, isNot(contains('submitPairingCode')), reason: 'nothing is sent before the answer');
      await tapText(t, 'Pair');
      expect(find.text('135 790'), findsOneWidget);
      // Waiting is not an answer.
      await advance(t, h, const Duration(seconds: 30));
      expect(await _phones(h), 0);
      expect(h.api.calls, isNot(contains('confirmPairing')));
      await tapText(t, 'Codes match');
      expect(find.text('Paired with Demo Phone'), findsOneWidget);
      await tapText(t, 'Done');
      expect(_panel, findsNothing);
      expect(await _phones(h), 1);
    });

    testWidgets('cancel at the question: nothing was sent', (t) async {
      final h = await _ask(t);
      await tapText(t, 'Cancel');
      expect(_panel, findsNothing);
      expect(h.api.calls, contains('cancelPairing'));
      expect(h.api.calls, isNot(contains('submitPairingCode')));
    });

    testWidgets('cancel at the codes: not paired, and the user is told to tap Unpair', (t) async {
      final h = await _codes(t);
      await tapText(t, 'Cancel');
      expect(find.text('Pairing cancelled'), findsOneWidget);
      expect(find.text(unpairHint), findsOneWidget);
      expect(h.api.calls, contains('cancelPairing'));
      expect(h.api.calls, isNot(contains('confirmPairing')));
      expect(await _phones(h), 0);
      await tapText(t, 'Start again');
      expect(_field, findsOneWidget);
    });

    testWidgets('codes left unanswered end after two minutes', (t) async {
      final h = await _codes(t);
      await advance(t, h, const Duration(seconds: 121));
      expect(find.text('Time ran out'), findsOneWidget);
      expect(find.text(unpairHint), findsOneWidget);
      expect(find.text('Codes match'), findsNothing);
      expect(await _phones(h), 0);
    });

    testWidgets('a used-up link fails and can start again', (t) async {
      final h = await _ask(t, link: 'conduit://pair?old=1');
      await tapText(t, 'Pair');
      expect(find.text('Pairing failed'), findsOneWidget);
      expect(find.text(pairingHint(FailureCode.pairingFailed)), findsOneWidget);
      await tapText(t, 'Start again');
      expect(t.widget<EditableText>(find.descendant(of: _field, matching: find.byType(EditableText))).controller.text, isEmpty, reason: 'the link is not kept');
      expect(await _phones(h), 0);
    });

    testWidgets('something else pasted: a plain hint, no question', (t) async {
      final h = await _startLink(t);
      await tapText(t, 'Continue');
      expect(find.byKey(const Key('pairing-input-error')), findsOneWidget);
      expect(h.api.calls, isNot(contains('readPairingLink')));
      await t.enterText(_field, '123456');
      await tapText(t, 'Continue');
      expect(find.textContaining('not a Conduit pairing link'), findsOneWidget);
      expect(find.text('Pair with this phone?'), findsNothing);
    });

    testWidgets('a failed save says what to do on the phone', (t) async {
      final h = await _codes(t);
      h.api.failNext('confirmPairing', FailureCode.hostUnavailable);
      await tapText(t, 'Codes match');
      expect(find.textContaining('tap Unpair'), findsOneWidget);
      expect(await _phones(h), 0);
    });

    testWidgets('the paste box expires after two minutes', (t) async {
      final h = await _startLink(t);
      expect(find.text('Expires in 2:00'), findsOneWidget);
      await advance(t, h, const Duration(seconds: 121));
      expect(find.text('The link expired'), findsOneWidget);
      expect(_field, findsNothing);
    });

    testWidgets('no phone on USB: plain failure copy', (t) async {
      await _startLink(t, scenario: 'disconnected');
      await t.enterText(_field, FakeConduitApi.pairingLink);
      await tapText(t, 'Continue');
      await tapText(t, 'Pair');
      expect(find.text('The phone is not connected'), findsOneWidget);
    });

    testWidgets('leaving Settings cancels a live attempt', (t) async {
      final h = await _codes(t);
      h.shell(t).go(ShellSection.home);
      await settle(t);
      expect(h.api.calls, contains('cancelPairing'));
      expect(await _phones(h), 0);
    });
  });

  group('QR pairing', () {
    Future<AppHarness> showQr(WidgetTester t) async {
      final h = await openPhones(t, scenario: 'pairingQr');
      await tapText(t, 'Pair with a QR code');
      expect(find.text(replaceWarning), findsOneWidget);
      expect(h.api.calls, isNot(contains('startQrPairing')), reason: 'the warning comes first');
      await tapText(t, 'Show the QR code');
      return h;
    }

    testWidgets('warning, QR code, countdown, codes, paired', (t) async {
      final h = await showQr(t);
      expect(find.byType(QrImageView), findsOneWidget);
      await advance(t, h, const Duration(seconds: 2));
      expect(find.text('Expires in 1:58'), findsOneWidget);
      await advance(t, h, const Duration(seconds: 3));
      expect(find.text('135 790'), findsOneWidget);
      expect(await _phones(h), 0);
      await tapText(t, 'Codes match');
      expect(find.text('Paired with Demo Phone'), findsOneWidget);
      expect(await _phones(h), 1);
    });

    testWidgets('cancel at the warning does nothing at all', (t) async {
      final h = await openPhones(t, scenario: 'pairingQr');
      await tapText(t, 'Pair with a QR code');
      await tapText(t, 'Cancel');
      expect(_panel, findsNothing);
      expect(h.api.calls, isNot(contains('startQrPairing')));
    });

    testWidgets('cancel with the code on screen', (t) async {
      final h = await showQr(t);
      await tapText(t, 'Cancel');
      expect(find.byType(QrImageView), findsNothing);
      expect(find.text(unpairHint), findsOneWidget);
      await advance(t, h, const Duration(seconds: 6));
      expect(await _phones(h), 0);
    });

    testWidgets('a start failure shows its copy', (t) async {
      final h = await openPhones(t, scenario: 'pairingQr');
      await tapText(t, 'Pair with a QR code');
      h.api.failNext('startQrPairing', FailureCode.pairingTimeout);
      await tapText(t, 'Show the QR code');
      expect(find.text('Pairing took too long'), findsOneWidget);
    });
  });
}
