import 'dart:async';

import 'package:conduit_windows/bridge/conduit_api.dart';
import 'package:conduit_windows/bridge/fake_conduit_api.dart';
import 'package:conduit_windows/bridge/fake_scenarios.dart' show demoPhoneId;
import 'package:conduit_windows/core/conduit_env.dart';
import 'package:conduit_windows/features/alerts/overlay_presenter.dart';
import 'package:flutter_test/flutter_test.dart';

/// Records every argument requestGenericSystemToast receives, as the object itself.
class _ToastSpy extends FakeConduitApi {
  _ToastSpy({super.scenario});

  final List<Object> toastArgs = [];

  @override
  Future<void> requestGenericSystemToast(GenericToastKind kind) {
    toastArgs.add(kind);
    return super.requestGenericSystemToast(kind);
  }
}

/// A phone whose clipboard news the test decides.
class _ClipPhone extends FakeConduitApi {
  _ClipPhone() : super(scenario: 'connectedUsb');

  final news = StreamController<ClipboardStatus>.broadcast();

  @override
  Stream<ClipboardStatus> get clipboard => news.stream;
}

class Rig {
  Rig(this.api, this.env, this.presenter);
  final FakeConduitApi api;
  final ConduitEnv env;
  final AlertOverlayPresenter presenter;
  final List<(String, String)> copied = [];
  int opened = 0;

  List<OverlaySpec> get shown => api.presentedOverlays;
  List<OverlaySpec> get alertsShown => shown.where((s) => s.kind == OverlayKind.alert).toList();

  Future<void> settings(AlertSettingsPatch p) async {
    await api.updateSettings(SettingsPatch(alerts: p));
    await pumpEventQueue();
  }

  Future<void> push(AlertItem a) async {
    api.pushAlert(a);
    await pumpEventQueue();
  }

  Future<void> tap(String overlayId, String actionId) async {
    api.simulateOverlayAction(overlayId, actionId);
    await pumpEventQueue();
  }
}

Future<Rig> rig({String scenario = 'connectedUsb', FakeConduitApi? api, bool copier = false}) async {
  final fake = api ?? FakeConduitApi(scenario: scenario);
  final env = ConduitEnv(fake);
  await env.start();
  late final Rig r;
  final p = AlertOverlayPresenter(env, copyOtp: copier ? (id, code) async => r.copied.add((id, code)) : null, onOpenAlerts: () => r.opened++);
  r = Rig(fake, env, p);
  p.start();
  await pumpEventQueue();
  addTearDown(() {
    p.dispose();
    env.dispose();
  });
  return r;
}

AlertItem alert(String id, {String pkg = 'com.example.chat', String? otp, bool sensitive = false, bool silent = false, bool ongoing = false}) => AlertItem(
      id: id,
      phoneId: demoPhoneId,
      packageName: pkg,
      appLabel: 'Chat',
      title: 'Robin',
      body: otp == null ? 'See you at 6' : 'Code $otp',
      otp: otp,
      when: DateTime.utc(2026, 12, 31, 9),
      isSensitive: sensitive,
      isSilent: silent,
      isOngoing: ongoing,
    );

void main() {
  group('policy', () {
    test('every FocusMode x behaviour x kind x switch', () {
      for (final focus in FocusMode.values) {
        for (final behavior in FocusBehavior.values) {
          for (final overlay in [true, false]) {
            for (final callOverlay in [true, false]) {
              final s = AlertSettings(overlayEnabled: overlay, callOverlayEnabled: callOverlay, focusModeBehavior: behavior);
              final why = '$focus $behavior overlay=$overlay call=$callOverlay';
              expect(overlayDecision(focus: focus, settings: s, kind: OverlayKind.call), callOverlay ? OverlayDecision.show : OverlayDecision.off, reason: why);
              final neutral = focus == FocusMode.normal || focus == FocusMode.unknown;
              final expected = !overlay
                  ? OverlayDecision.off
                  : neutral
                      ? OverlayDecision.show
                      : switch (behavior) {
                          FocusBehavior.deliver => OverlayDecision.show,
                          FocusBehavior.queue => OverlayDecision.queue,
                          FocusBehavior.suppress => OverlayDecision.suppress,
                        };
              expect(overlayDecision(focus: focus, settings: s, kind: OverlayKind.alert), expected, reason: why);
            }
          }
        }
      }
    });

    test('what the phone sends to the clipboard is announced once, without its content', () async {
      final api = _ClipPhone();
      final r = await rig(api: api);
      Future<void> moved(ClipboardDirection d, int second, [ClipboardKind kind = ClipboardKind.text]) async {
        api.news.add(ClipboardStatus(enabled: true, lastDirection: d, lastKind: kind, lastAt: DateTime.utc(2027, 1, 2, 9, 0, second)));
        await pumpEventQueue();
      }

      final before = r.shown.length;
      await moved(ClipboardDirection.toPhone, 1);
      expect(r.shown, hasLength(before), reason: 'the phone tells that one');
      await moved(ClipboardDirection.fromPhone, 2);
      expect(r.shown.last.overlayId, clipboardOverlayId);
      expect(r.shown.last.title, 'Text received from your phone');
      final once = r.shown.length;
      await moved(ClipboardDirection.fromPhone, 2);
      expect(r.shown, hasLength(once), reason: 'the same news again');
      await moved(ClipboardDirection.fromPhone, 3, ClipboardKind.image);
      expect(r.shown.last.title, 'Picture received from your phone');
      final shown = r.shown.length;
      await r.settings(const AlertSettingsPatch(overlayEnabled: false));
      await moved(ClipboardDirection.fromPhone, 4);
      expect(r.shown, hasLength(shown), reason: 'pop-ups are off');
    });

    test('ongoing, silent and stale alerts never pop up', () {
      expect(isPoppable(alert('x')), isTrue);
      expect(isPoppable(alert('x', ongoing: true)), isFalse);
      expect(isPoppable(alert('x', silent: true)), isFalse);
      expect(isPoppable(alert('x').copyWith(isStale: true)), isFalse);
    });
  });

  group('specs', () {
    test('alerts already on the phone at start go to the list only', () async {
      final r = await rig(scenario: 'demo');
      expect(r.shown, isEmpty);
    });

    test('a new alert becomes a toast built from the settings', () async {
      final r = await rig();
      await r.push(alert('n-1'));
      final s = r.alertsShown.single;
      expect(s.overlayId, 'alert:com.example.chat');
      expect(s.variant, OverlayVariant.toast);
      expect((s.appLabel, s.title, s.body), ('Chat', 'Robin', 'See you at 6'));
      expect(s.position, OverlayPosition.topRight);
      expect(s.autoDismissAfter, const Duration(seconds: 6));
      expect(s.tokenSet, 'pixel');
      expect(s.actions.map((a) => (a.id, a.kind)), [(OverlayActions.open, OverlayActionKind.secondary), (OverlayActions.dismiss, OverlayActionKind.dismiss)]);
      expect(r.api.visibleOverlays.keys, ['alert:com.example.chat']);
    });

    test('position, timeout and look come from Settings; top centre is a banner', () async {
      final r = await rig();
      await r.settings(const AlertSettingsPatch(overlayPosition: OverlayPosition.bottomRight, overlayTimeout: Duration(seconds: 11)));
      await r.api.updateSettings(const SettingsPatch(appearance: AppearanceSettingsPatch(look: AppLook.liquidGlass)));
      await r.push(alert('n-1'));
      expect((r.alertsShown.last.position, r.alertsShown.last.autoDismissAfter, r.alertsShown.last.tokenSet), (OverlayPosition.bottomRight, const Duration(seconds: 11), 'liquidGlass'));
      await r.settings(const AlertSettingsPatch(overlayPosition: OverlayPosition.topCenter));
      await r.push(alert('n-2', pkg: 'com.example.other'));
      expect((r.alertsShown.last.position, r.alertsShown.last.variant), (OverlayPosition.topCenter, OverlayVariant.banner));
    });

    test('a burst from one app updates its card instead of stacking', () async {
      final r = await rig(scenario: 'alertsBurst');
      r.api.advance(const Duration(seconds: 6));
      await pumpEventQueue();
      expect(r.api.calls.where((c) => c == 'showOverlay').length, 1);
      expect(r.api.calls.where((c) => c == 'updateOverlay').length, 2);
      expect(r.api.visibleOverlays.length, 1);
      expect(r.api.visibleOverlays.values.single.body, 'New message 3');
      // After the card timed out, the next alert shows a fresh one.
      r.api.advance(const Duration(seconds: 10));
      await pumpEventQueue();
      expect(r.api.visibleOverlays.values.single.body, 'New message 8');
    });

    test('sensitive alerts carry no content; ongoing and silent ones never pop up', () async {
      final r = await rig();
      await r.push(alert('s-1', sensitive: true, otp: '135790'));
      final s = r.alertsShown.single;
      expect((s.title, s.body), ('Hidden for privacy', 'Content from this app is not shown on the PC.'));
      expect(s.actions.map((a) => a.id), isNot(contains(OverlayActions.copyOtp)));
      await r.push(alert('o-1', pkg: 'a', ongoing: true));
      await r.push(alert('q-1', pkg: 'b', silent: true));
      expect(r.alertsShown, hasLength(1));
    });

    test('Copy code appears only with the OTP setting on and a private clipboard', () async {
      final none = await rig();
      await none.push(alert('c-1', otp: '246810'));
      expect(none.alertsShown.single.actions.map((a) => a.id), isNot(contains(OverlayActions.copyOtp)));

      final r = await rig(copier: true);
      await r.push(alert('c-1', otp: '246810'));
      expect(r.alertsShown.single.actions.first, const OverlayActionSpec(id: OverlayActions.copyOtp, label: 'Copy code', kind: OverlayActionKind.primary));
      await r.settings(const AlertSettingsPatch(otpActions: false));
      await r.push(alert('c-2', pkg: 'x', otp: '112233'));
      expect(r.alertsShown.last.actions.map((a) => a.id), isNot(contains(OverlayActions.copyOtp)));
    });

    test('a call this PC cannot answer says what to do instead of showing dead buttons', () {
      const s = AppSettings();
      final panel = callOverlaySpec(s, canControl: false);
      expect(panel.actions.map((a) => a.id), [OverlayActions.dismiss]);
      expect(panel.body, startsWith('Answer it on the phone.'));
      final ring = AlertItem(id: 'c', phoneId: demoPhoneId, packageName: 'com.example.dialer', title: 'Robin', body: 'Incoming call', when: DateTime.utc(2027, 1, 2), kind: AlertKind.call);
      expect(alertOverlaySpec(ring, s, callsOff: true).body, contains('turn on Calls in Conduit on the phone'));
      expect(alertOverlaySpec(ring, s).body, 'Incoming call');
      expect(alertOverlaySpec(alert('m'), s, callsOff: true).body, 'See you at 6');
    });

    test('the call panel shows no identity and leaves when the call stops ringing', () async {
      final r = await rig(scenario: 'ringingCall');
      final s = r.shown.single;
      expect((s.overlayId, s.kind, s.variant, s.title, s.autoDismissAfter), (callOverlayId, OverlayKind.call, OverlayVariant.callPanel, 'Incoming call', null));
      expect(s.actions.map((a) => a.id), [OverlayActions.answer, OverlayActions.decline]);
      await r.api.declineCall();
      await pumpEventQueue();
      expect(r.api.visibleOverlays, isEmpty);
    });
  });

  group('focus', () {
    test('queue holds alerts (still listed), calls still surface, Show queued presents them', () async {
      final r = await rig(scenario: 'focusAssistQueue');
      r.api.advance(const Duration(seconds: 9));
      await pumpEventQueue();
      expect(r.alertsShown, isEmpty);
      expect(r.presenter.queuedCount, 3);
      expect(r.env.alerts.value!.items.where((a) => a.body?.startsWith('New message') ?? false), hasLength(3));
      r.api.simulateIncomingCall();
      await pumpEventQueue();
      expect(r.shown.single.kind, OverlayKind.call);
      r.presenter.showQueued();
      await pumpEventQueue();
      expect(r.alertsShown, hasLength(3));
      expect(r.presenter.queuedCount, 0);
    });

    test('a queued alert dismissed meanwhile is not shown later', () async {
      final r = await rig(scenario: 'focusAssistQueue');
      r.api.advance(const Duration(seconds: 3));
      await pumpEventQueue();
      final id = r.env.alerts.value!.items.first.id;
      await r.api.dismissAlert(id);
      await pumpEventQueue();
      expect(r.presenter.queuedCount, 0);
    });

    test('suppress shows nothing and queues nothing; deliver shows', () async {
      final r = await rig();
      r.api.simulateFocus(FocusMode.fullScreenApp);
      await r.settings(const AlertSettingsPatch(focusModeBehavior: FocusBehavior.suppress));
      await r.push(alert('f-1'));
      expect((r.alertsShown.length, r.presenter.queuedCount), (0, 0));
      await r.settings(const AlertSettingsPatch(focusModeBehavior: FocusBehavior.deliver));
      await r.push(alert('f-2'));
      expect(r.alertsShown, hasLength(1));
    });

    test('pop-ups off hides alerts but not calls; call panel off hides calls', () async {
      final r = await rig();
      await r.settings(const AlertSettingsPatch(overlayEnabled: false));
      await r.push(alert('p-1'));
      expect(r.alertsShown, isEmpty);
      r.api.simulateIncomingCall();
      await pumpEventQueue();
      expect(r.shown.single.kind, OverlayKind.call);
      await r.api.declineCall();
      await r.settings(const AlertSettingsPatch(callOverlayEnabled: false));
      r.api.simulateIncomingCall();
      await pumpEventQueue();
      expect(r.shown, hasLength(1));
    });
  });

  group('overlay actions', () {
    test('dismiss dismisses the alert on the phone and the card', () async {
      final r = await rig();
      await r.push(alert('d-1'));
      await r.tap('alert:com.example.chat', OverlayActions.dismiss);
      expect(r.api.calls, containsAll(['dismissAlert', 'dismissOverlay']));
      expect(r.env.alerts.value!.items.map((a) => a.id), isNot(contains('d-1')));
      expect(r.api.visibleOverlays, isEmpty);
    });

    test('answer and decline drive the call', () async {
      final r = await rig(scenario: 'ringingCall');
      await r.tap(callOverlayId, OverlayActions.answer);
      expect(r.env.call.value!.phase, CallPhase.active);
      expect(r.api.visibleOverlays, isEmpty);
      r.api.simulateIncomingCall();
      await pumpEventQueue();
      expect(r.api.visibleOverlays.keys, [callOverlayId]);
      await r.tap(callOverlayId, OverlayActions.decline);
      expect(r.env.call.value!.phase, CallPhase.idle);
      expect(r.api.calls, containsAllInOrder(['answerCall', 'declineCall']));
    });

    test('copy code hands the code to the private clipboard; open goes to Alerts', () async {
      final r = await rig(copier: true);
      await r.push(alert('o-1', otp: '975310'));
      await r.tap('alert:com.example.chat', OverlayActions.copyOtp);
      expect(r.copied, [('o-1', '975310')]);
      expect(r.env.alerts.value!.items.map((a) => a.id), contains('o-1'));
      await r.push(alert('o-2', pkg: 'y'));
      await r.tap('alert:y', OverlayActions.open);
      expect(r.opened, 1);
      expect(r.api.visibleOverlays, isEmpty);
    });

    test('dismissing an alert in the list takes its card away', () async {
      final r = await rig();
      await r.push(alert('l-1'));
      await r.api.dismissAlert('l-1');
      await pumpEventQueue();
      expect(r.api.visibleOverlays, isEmpty);
    });
  });

  group('generic Windows toast', () {
    test('off by default: never requested', () async {
      final r = await rig();
      expect(const AlertSettings().genericSystemToast, isFalse);
      await r.push(alert('g-1'));
      expect(r.api.genericToasts, isEmpty);
    });

    test('on: the enum only, once per burst, and no alert text reaches it or any print', () async {
      final printed = <String>[];
      await runZoned(() async {
        final spy = _ToastSpy(scenario: 'connectedUsb');
        final r = await rig(api: spy, copier: true);
        await r.settings(const AlertSettingsPatch(genericSystemToast: true));
        for (var i = 0; i < 4; i++) {
          await r.push(alert('t-$i', pkg: 'p$i', otp: '80808$i'));
        }
        r.api.simulateIncomingCall();
        await pumpEventQueue();
        expect(r.api.genericToasts, [GenericToastKind.phoneAlert]);
        expect(spy.toastArgs, everyElement(isA<GenericToastKind>()));
        final words = ['Robin', 'See you', 'Code', '80808', 'Chat'];
        for (final a in spy.toastArgs) {
          for (final w in words) {
            expect(a.toString(), isNot(contains(w)));
          }
        }
        r.presenter.stop();
      }, zoneSpecification: ZoneSpecification(print: (_, _, _, line) => printed.add(line)));
      expect(printed, isEmpty);
    });

    test('a ringing call asks for the call kind; no toast when Windows cannot show one', () async {
      final r = await rig(scenario: 'connectedUsb');
      await r.settings(const AlertSettingsPatch(genericSystemToast: true));
      r.api.simulateIncomingCall();
      await pumpEventQueue();
      expect(r.api.genericToasts, [GenericToastKind.call]);

      final w10 = await rig(scenario: 'windows10Fallbacks');
      await w10.settings(const AlertSettingsPatch(genericSystemToast: true));
      await w10.push(alert('w-1'));
      expect(w10.api.genericToasts, isEmpty);
    });
  });
}
