// The PC Mode host's protocol and views, pumped with plain models (no window, no process).

import 'package:conduit_windows/pcmode/host/pcmode_host.dart';
import 'package:conduit_windows/pcmode/host/pcmode_protocol.dart';
import 'package:conduit_windows/pcmode/host/popover_views.dart';
import 'package:conduit_windows/pcmode/host/taskbar_view.dart';
import 'package:conduit_windows/pcmode/pc_mode_taskbar_core.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart' show MaterialApp, Material, MaterialType;

Widget _host(Widget child, {double width = 1400}) => MaterialApp(
      home: Material(
        type: MaterialType.transparency,
        child: Align(alignment: Alignment.bottomLeft, child: SizedBox(width: width, child: SingleChildScrollView(child: child))),
      ),
    );

const _state = PcModeHostState(
  items: [
    HostAppEntry(package: 'com.android.settings', label: 'Settings', isPinned: true, isRunning: true, isFocused: true),
    HostAppEntry(package: 'org.mozilla.firefox', label: 'Firefox', isPinned: true),
  ],
  windows: [HostWindowEntry(taskId: 7, package: 'com.android.settings', label: 'Settings', width: 1280, height: 900, isFocused: true)],
  layout: 'split50',
  unreadCount: 120,
  routeIcon: 'usb',
  routeText: 'USB · 2 ms',
  batteryPercent: 82,
);

void main() {
  test('state round-trips through JSON', () {
    final s = PcModeHostState(
      items: _state.items,
      windows: _state.windows,
      layout: 'grid2x2',
      popover: HostPopover.quickSettings,
      quickSettings: const HostQuickSettingsState(toggles: {'wifi': true, 'bluetooth': null}, pending: {'wifi'}, volumeLevel: 7, volumeMax: 15, confirmation: 'wifiOff'),
      notifications: const HostNotificationsState(cards: [HostCard(key: 'k', package: 'com.a.b', appLabel: 'A', title: HostCard.redactedTitle, text: HostCard.redactedText, redacted: true)]),
      drawer: const HostDrawerState(apps: [HostDrawerApp(package: 'com.a.b', label: 'A', isSystem: true)], pinned: {'com.a.b'}, width: 800, height: 527, openCount: 3),
    );
    final back = PcModeHostState.fromJson(decodeHostLine(encodeHostLine(s.toJson()).trim())!);
    expect(back.items.first.label, 'Settings');
    expect(back.layout, 'grid2x2');
    expect(back.popover, HostPopover.quickSettings);
    expect(back.quickSettings!.toggles, {'wifi': true, 'bluetooth': null});
    expect(back.quickSettings!.pending, {'wifi'});
    expect(back.quickSettings!.confirmation, 'wifiOff');
    expect(back.notifications!.cards.single.redacted, isTrue);
    expect(back.drawer!.openCount, 3);
    expect(back.drawer!.apps.single.isSystem, isTrue);
    const g = PcModeHostGeometry(strip: ScreenRect(0, 1032, 1920, 72), scale: 1.5, workArea: ScreenRect(0, 0, 1920, 1104), desktopArea: ScreenRect(0, 72, 1920, 960), visible: true);
    expect(PcModeHostGeometry.fromJson(g.toJson()), g);
    expect(decodeHostLine('not json'), isNull);
  });

  test('popovers sit above the strip inside the work area; the window is their bounding box', () {
    const strip = Rect.fromLTWH(0, 0, 1920, 48);
    const work = Rect.fromLTWH(0, -1000, 1920, 1048);
    final qs = placePopover(size: const Size(384, 500), strip: strip, work: work, trailingInset: 16);
    expect(qs, const Rect.fromLTWH(1920 - 16 - 384, -10 - 500, 384, 500));
    final left = placePopover(size: const Size(384, 300), strip: strip, work: work, anchorX: 20);
    expect(left.left, 8);
    final tall = placePopover(size: const Size(360, 5000), strip: strip, work: work, anchorX: 900);
    expect(tall.top, -1000);
    final layout = HostLayout(strip: strip, popover: qs);
    expect(layout.windowRect(const ScreenRect(0, 1032, 2880, 72), 1.5), const ScreenRect(0, 267, 2880, 837));
  });

  testWidgets('taskbar renders apps, badge and route, and reports clicks', (tester) async {
    final actions = <String>[];
    await tester.pumpWidget(_host(TaskbarView(
      state: _state,
      onAction: (name, [args = const {}]) => actions.add('$name ${args.values.join(',')}'.trim()),
      onMenu: (_, _) {},
      anchors: TaskbarAnchors(),
    )));
    await tester.pump();
    expect(find.text('99+'), findsOneWidget);
    expect(find.text('USB · 2 ms'), findsOneWidget);
    expect(find.text('82%'), findsOneWidget);
    await tester.tap(find.byWidgetPredicate((w) => w is Semantics && w.properties.label == 'Quick Settings'));
    await tester.pump();
    await tester.tap(find.byWidgetPredicate((w) => w is Semantics && w.properties.label == '60/40 Split'));
    await tester.pump();
    expect(actions, ['toggleQuickSettings', 'selectLayout split60']);
  });

  testWidgets('overview and quick settings popovers render their models', (tester) async {
    final actions = <String>[];
    void act(String name, [Map<String, Object?> args = const {}]) => actions.add('$name ${args.values.join(',')}'.trim());
    await tester.pumpWidget(_host(OverviewPopover(windows: _state.windows, onAction: act, onMenu: (_, _) {})));
    expect(find.text('Open Windows'), findsOneWidget);
    expect(find.text('Focused · 1280 × 900'), findsOneWidget);
    await tester.tap(find.text('Settings'));
    await tester.pump();
    expect(actions.last, 'focusWindow 7');

    await tester.pumpWidget(_host(QuickSettingsPopover(
      model: const HostQuickSettingsState(
        deviceModel: 'V2437',
        systemLoaded: true,
        toggles: {'wifi': true, 'mobileData': false, 'bluetooth': true, 'airplane': false, 'doNotDisturb': false, 'location': true},
        ringer: 'normal',
        volumeLevel: 7,
        volumeMax: 15,
        confirmation: 'airplaneOn',
      ),
      onAction: act,
    )));
    expect(find.text('V2437'), findsOneWidget);
    expect(find.text('7/15'), findsOneWidget);
    expect(find.text('Turn On Airplane Mode'), findsOneWidget);
    await tester.tap(find.text('Wi-Fi'));
    await tester.pump();
    expect(actions.last, 'qs toggleSystem,wifi');
    await tester.tap(find.text('Ring'));
    await tester.pump();
    expect(actions.last, 'qs cycleRinger');
  });

  testWidgets('notifications popover shows redacted cards without content and replies', (tester) async {
    final actions = <Map<String, Object?>>[];
    await tester.pumpWidget(_host(NotificationsPopover(
      model: const HostNotificationsState(cards: [
        HostCard(key: 'a', package: 'com.whatsapp', appLabel: 'WhatsApp', title: 'Ana', text: 'Hi', canReply: true),
        HostCard(key: 'b', package: 'com.bank', appLabel: 'Bank', title: HostCard.redactedTitle, text: HostCard.redactedText, redacted: true),
      ]),
      onAction: (name, [args = const {}]) => actions.add({'name': name, ...args}),
    )));
    expect(find.text(HostCard.redactedTitle), findsOneWidget);
    await tester.tap(find.text('Reply'));
    await tester.pump();
    await tester.enterText(find.byType(EditableText), 'On my way');
    await tester.testTextInput.receiveAction(TextInputAction.done);
    await tester.pump();
    expect(actions.last, {'name': 'reply', 'key': 'a', 'text': 'On my way'});
    await tester.tap(find.text('Dismiss').last);
    expect(actions.last, {'name': 'dismissNotification', 'key': 'b'});
  });

  testWidgets('app drawer filters and launches the first match', (tester) async {
    final actions = <String>[];
    await tester.pumpWidget(_host(
      AppDrawerPopover(
        drawer: const HostDrawerState(
          apps: [HostDrawerApp(package: 'com.android.camera', label: 'Camera', isSystem: true), HostDrawerApp(package: 'org.example.cafe', label: 'Café')],
          installedCount: 2,
          width: 900,
          height: 600,
        ),
        onAction: (name, [args = const {}]) => actions.add('$name ${args.values.join(',')}'),
        onMenu: (_, _) {},
      ),
    ));
    expect(find.text('Camera'), findsOneWidget);
    expect(find.text('System 1'), findsOneWidget);
    await tester.enterText(find.byType(EditableText), 'cafe');
    await tester.pump();
    expect(find.text('Camera'), findsNothing);
    await tester.testTextInput.receiveAction(TextInputAction.done);
    expect(actions.single, 'launch org.example.cafe');
  });
}
