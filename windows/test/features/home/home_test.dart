import 'package:conduit_windows/bridge/conduit_api.dart';
import 'package:conduit_windows/bridge/fake_conduit_api.dart';
import 'package:conduit_windows/conduit_app.dart';
import 'package:conduit_windows/core/conduit_env.dart';
import 'package:conduit_windows/features/home/incoming_cards.dart';
import 'package:conduit_windows/features/home/now_playing_card.dart';
import 'package:conduit_windows/features/home/quick_actions.dart';
import 'package:conduit_windows/features/home/send_to_phone.dart';
import 'package:conduit_windows/features/home/telemetry_tiles.dart';
import 'package:conduit_windows/shell/conduit_shell.dart';
import 'package:flutter/widgets.dart' hide ClipboardStatus;
import 'package:flutter_test/flutter_test.dart';

import '../../support/harness.dart';

final _hero = find.byKey(const ValueKey('home.hero'));

Finder inHero(String text) => find.descendant(of: _hero, matching: find.textContaining(text));

Finder button(String label) => find.bySemanticsLabel(label);

Future<void> tapButton(WidgetTester t, String label) async {
  await t.ensureVisible(button(label).first);
  await t.pump();
  await t.tap(button(label).first);
  await settle(t);
}

/// Like pumpConduit, but on a given fake (for metadata the scenarios do not have).
Future<FakeConduitApi> pumpWith(WidgetTester t, FakeConduitApi api) async {
  await loadAppFonts();
  t.view.physicalSize = const Size(1280, 820);
  t.view.devicePixelRatio = 1;
  addTearDown(t.view.reset);
  final env = ConduitEnv(api);
  await t.runAsync(env.start);
  await t.pumpWidget(ConduitApp(env: env));
  await settle(t);
  addTearDown(() async {
    await t.pumpWidget(const SizedBox());
    env.dispose();
  });
  return api;
}

class _MediaApi extends FakeConduitApi {
  _MediaApi(this.metadata) : super(scenario: 'connectedUsb');

  final MediaMetadata? metadata;

  @override
  Future<NowPlaying> nowPlayingSnapshot() async => NowPlaying(metadata: metadata, updatedAt: now, sequence: 50);
}

void main() {
  group('connection hero', () {
    testWidgets('demo / connectedUsb: online over USB, never claims Wi-Fi', (t) async {
      for (final scenario in ['demo', 'connectedUsb']) {
        await pumpConduit(t, scenario: scenario);
        expect(inHero('Connected over USB'), findsOneWidget, reason: scenario);
        expect(inHero('Demo Phone'), findsOneWidget);
        expect(inHero('USB'), findsWidgets);
        expect(inHero('Wi-Fi'), findsNothing);
        expect(inHero('This PC:'), findsNothing);
        for (final b in ['Disconnect', 'Probe now', 'Hold route', 'Connection settings']) {
          expect(button(b), findsOneWidget, reason: b);
        }
        expect(find.text('Phone not connected'), findsNothing);
      }
    });

    testWidgets('connectedWifi shows the route and this PC address', (t) async {
      await pumpConduit(t, scenario: 'connectedWifi');
      expect(inHero('Connected over Wi-Fi'), findsOneWidget);
      expect(inHero('Wi-Fi · local network'), findsOneWidget);
      expect(inHero('This PC: 192.168.50.20'), findsOneWidget);
    });

    testWidgets('pairedOffline: honest, probe in the hero, Connect in the body, then connecting and online', (t) async {
      final h = await pumpConduit(t, scenario: 'pairedOffline');
      expect(inHero('Phone not reachable'), findsOneWidget);
      expect(button('Probe now'), findsOneWidget);
      expect(button('Disconnect'), findsNothing);
      expect(find.text('Phone not connected'), findsOneWidget);
      expect(find.byType(TelemetryTiles), findsNothing);
      await tapButton(t, 'Probe now');
      expect(h.api.calls, contains('probeNow'));
      await tapButton(t, 'Connect');
      expect(inHero('Connecting…'), findsOneWidget);
      expect(find.text('Connecting to the phone…'), findsOneWidget);
      expect(button('Cancel'), findsOneWidget);
      h.api.advance(const Duration(seconds: 1));
      await settle(t);
      expect(inHero('Connected over Wi-Fi'), findsOneWidget);
      expect(find.byType(TelemetryTiles), findsOneWidget);
    });

    testWidgets('disconnected: no phone paired, offers pairing', (t) async {
      await pumpConduit(t, scenario: 'disconnected');
      expect(inHero('Welcome to Conduit'), findsOneWidget);
      expect(inHero('No phone paired'), findsOneWidget);
      expect(button('Pair a phone'), findsOneWidget);
      expect(button('Probe now'), findsNothing);
      await tapButton(t, 'Pair a phone');
      expect(t.state<ConduitShellState>(find.byType(ConduitShell)).section.name, 'settings');
    });

    testWidgets('hold, release and disconnect go through the contract', (t) async {
      final h = await pumpConduit(t);
      await tapButton(t, 'Hold route');
      expect(inHero('Route held'), findsOneWidget);
      expect(find.textContaining('phone features wait'), findsOneWidget);
      await tapButton(t, 'Release route');
      expect(inHero('Connected over USB'), findsOneWidget);
      await tapButton(t, 'Disconnect');
      expect(inHero('Disconnected'), findsOneWidget);
      expect(h.api.calls, containsAll(['setRouteHold', 'disconnect']));
    });

    testWidgets('windows10Fallbacks explains what is off and why', (t) async {
      await pumpConduit(t, scenario: 'windows10Fallbacks');
      expect(find.textContaining('Windows 10: best-effort support'), findsOneWidget);
      expect(inHero('Connected over USB'), findsOneWidget);
    });
  });

  group('telemetry', () {
    testWidgets('demo tiles: charging over USB, network, storage', (t) async {
      await pumpConduit(t);
      for (final s in ['76%', 'Charging', 'Wi-Fi', '3 of 4 bars', '41.0 GB free', 'of 128 GB']) {
        expect(find.text(s), findsOneWidget, reason: s);
      }
    });

    testWidgets('a Wi-Fi phone reports it is on battery', (t) async {
      await pumpConduit(t, scenario: 'connectedWifi');
      expect(find.text('On battery'), findsOneWidget);
    });

    test('null fields say not reported', () {
      final t = Telemetry(updatedAt: DateTime.utc(2026), sequence: 0);
      expect(batteryText(t), ('battery_std', '–', 'Not reported'));
      expect(networkText(t).$3, 'Not reported');
      expect(storageText(t).$3, 'Not reported');
      final partial = Telemetry(batteryPercent: 100, network: PhoneNetwork.cellular, storageFreeBytes: 950000000, updatedAt: DateTime.utc(2026), sequence: 1);
      expect(batteryText(partial), ('battery_full', '100%', 'Charging not reported'));
      expect(networkText(partial), ('signal_cellular_alt', 'Mobile data', 'Signal not reported'));
      expect(storageText(partial).$2, '950 MB free');
      expect(storageText(partial).$4, isNull);
    });

    testWidgets('a telemetry snapshot failure shows the failure and Retry', (t) async {
      final api = FakeConduitApi(scenario: 'connectedUsb')..failNext('telemetrySnapshot', FailureCode.timeout);
      await pumpWith(t, api);
      expect(find.text('The phone did not answer in time'), findsOneWidget);
      await tapButton(t, 'Retry');
      expect(find.text('76%'), findsOneWidget);
    });
  });

  group('clipboard', () {
    test('metadata only', () {
      expect(clipboardLine(null), 'Reading clipboard status…');
      expect(clipboardLine(const ClipboardStatus(enabled: false)), 'Off');
      expect(clipboardLine(const ClipboardStatus(enabled: true)), 'On · nothing copied yet');
      expect(clipboardLine(const ClipboardStatus(enabled: true, lastDirection: ClipboardDirection.fromPhone, lastKind: ClipboardKind.image)), 'Copied from phone (image)');
      expect(clipboardLine(const ClipboardStatus(enabled: true, pausedReason: 'concealed')), 'Skipped a hidden item');
    });

    testWidgets('copy now, then turn sync off: the copy tile says why it is off', (t) async {
      final h = await pumpConduit(t);
      expect(find.text('On · nothing copied yet'), findsOneWidget);
      await tapButton(t, 'Copy clipboard to phone');
      expect(find.text('Copied to phone'), findsWidgets);
      await tapButton(t, 'Clipboard sync');
      expect(find.text('Off'), findsOneWidget);
      expect(find.text('Turn on clipboard sync first'), findsOneWidget);
      expect((await h.api.getSettings()).clipboard.syncEnabled, isFalse);
    });

    testWidgets('clipboardActive shows the last direction', (t) async {
      await pumpConduit(t, scenario: 'clipboardActive');
      expect(find.text('Copied from phone'), findsOneWidget);
    });
  });

  group('now playing', () {
    testWidgets('metadata, local ticker, play/pause and next', (t) async {
      final h = await pumpConduit(t);
      expect(find.text('Morning Run'), findsOneWidget);
      expect(find.text('Sample Artist — Demo Mix'), findsOneWidget);
      expect(find.text('3:42'), findsOneWidget);
      expect(find.text('1:05'), findsOneWidget);
      await t.pump(const Duration(seconds: 3));
      expect(find.text('1:08'), findsOneWidget);
      await tapButton(t, 'Pause');
      expect(find.text('Paused'), findsOneWidget);
      expect(find.text('1:08'), findsNothing);
      await t.pump(const Duration(seconds: 2));
      expect(find.text('1:05'), findsOneWidget, reason: 'paused: the ticker stops');
      await tapButton(t, 'Next track');
      expect(find.text('Next Track'), findsOneWidget);
      expect(h.api.calls.where((c) => c == 'playerAction'), hasLength(2));
    });

    testWidgets('controls the metadata says are unavailable are disabled with the reason', (t) async {
      final api = await pumpWith(t, _MediaApi(const MediaMetadata(title: 'A talk', isPlaying: false, position: Duration(seconds: 10), duration: Duration(minutes: 30), canSeek: false, canNext: false, canPrev: false)));
      expect(find.text('A talk'), findsOneWidget);
      expect(find.textContaining('does not allow skipping tracks'), findsOneWidget);
      expect(find.textContaining('Seeking is not available'), findsOneWidget);
      final before = api.calls.length;
      await t.ensureVisible(button('Next track'));
      await t.tap(button('Next track'), warnIfMissed: false);
      await settle(t);
      expect(api.calls.length, before);
      expect(t.getSemantics(button('Next track')).flagsCollection.isEnabled, isNot(true));
    });

    testWidgets('nothing playing', (t) async {
      await pumpWith(t, _MediaApi(null));
      expect(find.text('Nothing playing'), findsOneWidget);
      expect(button('Play'), findsNothing);
    });

    test('media times', () {
      expect(mediaTime(const Duration(seconds: 65)), '1:05');
      expect(mediaTime(const Duration(hours: 1, minutes: 2, seconds: 9)), '1:02:09');
    });
  });

  group('send to phone', () {
    test('drafts: links need http or https', () {
      expect(classifyDraft('').kind, DraftKind.empty);
      expect(classifyDraft('  hello there ').kind, DraftKind.text);
      expect(classifyDraft('10:30 at the cafe').kind, DraftKind.text);
      expect(classifyDraft('https://example.com/a?b=1').uri, Uri.parse('https://example.com/a?b=1'));
      expect(classifyDraft('www.example.com').uri, Uri.parse('https://www.example.com'));
      for (final bad in ['ftp://example.com/x', 'javascript:alert(1)', 'http://', 'file:///C:/Windows']) {
        expect(classifyDraft(bad).kind, DraftKind.badLink, reason: bad);
      }
      expect(classifyDraft('x' * (maxSendLength + 1)).kind, DraftKind.tooLong);
    });

    testWidgets('a link goes with sendUriToPhone and is remembered for this session only', (t) async {
      final h = await pumpConduit(t);
      final field = find.byType(EditableText);
      await t.ensureVisible(field);
      await t.enterText(field, 'https://example.com/page');
      await settle(t);
      expect(find.text('Opens example.com on the phone.'), findsOneWidget);
      await tapButton(t, 'Send link');
      expect(h.api.sentUris, [Uri.parse('https://example.com/page')]);
      expect(find.text('Sent this session'), findsOneWidget);
      expect(find.text('example.com'), findsOneWidget);
      expect(t.widget<EditableText>(field).controller.text, isEmpty);
    });

    testWidgets('a bad link is refused as a link and can go as text', (t) async {
      final h = await pumpConduit(t);
      final field = find.byType(EditableText);
      await t.ensureVisible(field);
      await t.enterText(field, 'ftp://example.com/x');
      await settle(t);
      expect(find.textContaining('Only http and https links'), findsOneWidget);
      expect(button('Send link'), findsNothing);
      await tapButton(t, 'Send as text');
      expect(h.api.sentUris, isEmpty);
      expect(h.api.calls, contains('sendTextToPhone'));
    });

    testWidgets('empty text cannot be sent; a failure keeps the text', (t) async {
      final h = await pumpConduit(t);
      expect(t.getSemantics(button('Send text')).flagsCollection.isEnabled, isNot(true));
      final field = find.byType(EditableText);
      await t.ensureVisible(field);
      await t.enterText(field, 'hello');
      await settle(t);
      h.api.failNext('sendTextToPhone', FailureCode.phoneBusy);
      await tapButton(t, 'Send text');
      expect(find.text('The phone is busy'), findsOneWidget);
      expect(t.widget<EditableText>(field).controller.text, 'hello');
    });
  });

  group('handoff and share', () {
    testWidgets('a handoff asks first, Open answers accept and removes the card', (t) async {
      final h = await pumpConduit(t);
      h.api.simulateHandoff(HandoffKind.url, title: 'Recipe', url: 'https://example.com/r');
      await settle(t);
      expect(find.text('Open on this PC?'), findsOneWidget);
      expect(find.text('Recipe · example.com'), findsOneWidget);
      expect(h.api.openedUris, isEmpty);
      await tapButton(t, 'Open');
      expect(h.api.calls, contains('respondToHandoff'));
      expect(find.text('Open on this PC?'), findsNothing);
    });

    testWidgets('a share can be dismissed', (t) async {
      final h = await pumpConduit(t);
      h.api.simulateShare(ShareKind.text, preview: 'Hello\nworld');
      await settle(t);
      expect(find.text('Save on this PC?'), findsOneWidget);
      expect(find.text('Hello world'), findsOneWidget);
      await tapButton(t, 'Dismiss');
      expect(h.api.calls, contains('respondToShare'));
      expect(find.text('Save on this PC?'), findsNothing);
    });

    testWidgets('a session-cache file says it lasts for this session', (t) async {
      await pumpConduit(t);
      final env = t.element(find.byType(ConduitShell));
      await t.pumpWidget(ConduitScope(
        env: ConduitScope.read(env),
        child: Directionality(
          textDirection: TextDirection.ltr,
          child: HandoffCard(
            request: HandoffRequest(id: 'h1', phoneId: 'p', kind: HandoffKind.file, title: 'scan.pdf', localPath: r'C:\cache\scan.pdf', receivedAt: DateTime.utc(2026)),
            onDecided: () {},
          ),
        ),
      ));
      expect(find.textContaining('for this session only'), findsOneWidget);
    });
  });

  group('goldens', () {
    for (final scenario in ['demo', 'pairedOffline']) {
      for (final (name, look) in [('pixel', AppLook.pixel), ('glass', AppLook.liquidGlass)]) {
        testWidgets('home, $scenario, $name', (t) async {
          final app = await pumpConduit(t, scenario: scenario);
          await app.api.updateSettings(SettingsPatch(appearance: AppearanceSettingsPatch(look: look)));
          await settle(t);
          await expectLater(find.byType(ConduitShell), matchesGoldenFile('goldens/home_${scenario}_$name.png'));
        });
      }
    }
  });
}
