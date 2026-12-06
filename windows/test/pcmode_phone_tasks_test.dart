// Ports PhoneTasksTests, PhoneShellCommandTests, PhoneSystemControlsTests and AppWindowFixtureTests
// (../macos/Tests/ConduitHelpersTests) over the same V2437 fixtures.

import 'dart:io';

import 'package:conduit_windows/pcmode/phone_shell_command.dart';
import 'package:conduit_windows/pcmode/phone_system_controls.dart';
import 'package:conduit_windows/pcmode/phone_tasks.dart';
import 'package:conduit_windows/scrcpy/scrcpy_output.dart';
import 'package:flutter_test/flutter_test.dart';

String fixture(String name) => File('test/fixtures/V2437-OriginOS6/$name').readAsStringSync();

PixelRect r(int l, int t, int rr, int b) => PixelRect.of(l, t, rr, b)!;

void main() {
  group('PhoneTaskParser', () {
    test('parses stack list with displays, bounds, visibility and z-order', () {
      final tasks = PhoneTaskParser.parseStackList(fixture('stack-list-1.txt'));
      expect(tasks.map((t) => t.taskId), [1094, 1093, 1092, 655, 1086]);
      final files = tasks.first;
      expect(files.component, 'com.android.filemanager/com.android.filemanager.FileManagerActivity');
      expect(files.package, 'com.android.filemanager');
      expect(files.rootTaskId, 1094);
      expect(files.displayId, 37);
      expect(files.bounds, r(754, 165, 1166, 897));
      expect(files.isVisible, isTrue);
      expect(files.zOrder, 0);
      expect(tasks[2].rootTaskId, 1091);
      expect(tasks[2].zOrder, 2);
      expect(tasks[3].displayId == 0 && tasks[3].zOrder == 0, isTrue);
      expect(tasks[4].isVisible == false && tasks[4].zOrder == 1, isTrue);
    });

    test('bounds follow a resize', () {
      final tasks = PhoneTaskParser.parseStackList(fixture('stack-list-1-resized.txt'));
      expect(tasks.firstWhere((t) => t.taskId == 1093).bounds, r(0, 0, 960, 1080));
      expect(tasks.firstWhere((t) => t.taskId == 1094).bounds, r(960, 0, 1920, 1080));
    });

    test('CRLF output parses the same', () {
      final crlf = fixture('stack-list-1.txt').replaceAll('\n', '\r\n');
      expect(PhoneTaskParser.parseStackList(crlf).map((t) => t.taskId), [1094, 1093, 1092, 655, 1086]);
    });

    test('dumpsys gives modes and types only from display sections', () {
      final details = PhoneTaskParser.parseDumpsysActivities(fixture('dumpsys-activities-1.txt'));
      expect(details.map((d) => d.taskId), [1094, 1093, 1091, 1092, 654, 655, 1086, 2, 4, 3, 5]);
      final files = details.first;
      expect(files.displayId, 37);
      expect(files.windowingMode, TaskWindowingMode.freeform);
      expect(files.activityType, TaskActivityType.standard);
      expect(files.isVisible, isTrue);
      expect(files.rootTaskId, isNull);
      expect(details.firstWhere((d) => d.taskId == 1092).rootTaskId, 1091);
      expect(details.firstWhere((d) => d.taskId == 1091).activityType, TaskActivityType.home);
      expect(details.firstWhere((d) => d.taskId == 4).windowingMode, TaskWindowingMode.multiWindow);
    });

    test('snapshot merges modes and picks PC Mode windows', () {
      final tasks = PhoneTaskSnapshot.parse(fixture('pc-mode-snapshot.txt'));
      final onDisplay = tasks.where((t) => t.displayId == 91).toList();
      expect(onDisplay.map((t) => t.taskId), [1289, 1288, 1287, 1285]);
      expect(onDisplay[0].windowingMode, TaskWindowingMode.freeform);
      expect(onDisplay[2].windowingMode, TaskWindowingMode.fullscreen);
      expect(onDisplay[3].rootActivityType, TaskActivityType.home);
      expect(PcModeTasks.windows(tasks, 91).map((t) => t.package), ['com.android.filemanager', 'com.android.settings']);
      expect(PcModeTasks.windows(tasks, 0).map((t) => t.package), ['com.example.chat']);
    });

    test('launch trampoline is never a window', () {
      const trampoline = 'RootTask id=1290 bounds=[1040,180][1452,912] displayId=91 userId=0\n'
          '  taskId=1290: com.conduit.companion/com.conduit.companion.DesktopLaunchActivity bounds=[1040,180][1452,912] userId=0 visible=true topActivity=ComponentInfo{com.conduit.companion/com.conduit.companion.DesktopLaunchActivity}\n\n';
      final tasks = PhoneTaskSnapshot.parse(trampoline + fixture('pc-mode-snapshot.txt'));
      final top = tasks.firstWhere((t) => t.displayId == 91);
      expect(top.component, PcModeTasks.launchTrampolineComponent);
      expect(top.zOrder, 0);
      expect(top.windowingMode, isNull);
      final windows = PcModeTasks.windows(tasks, 91);
      expect(windows.map((t) => t.package), ['com.android.filemanager', 'com.android.settings']);
    });

    test('snapshot without marker falls back to the stack list', () {
      final tasks = PhoneTaskSnapshot.parse(fixture('stack-list-1.txt'));
      expect(tasks.length, 5);
      expect(tasks.every((t) => t.windowingMode == null), isTrue);
    });

    test('malformed lines are skipped', () {
      const text = 'RootTask id=x bounds=[0,0][10,10] displayId=3 userId=0\n'
          '  taskId=9: com.a.b/.Main bounds=[0,0][10,10] userId=0 visible=true\n'
          'RootTask id=7 bounds=[0,0][10,10] displayId=3 userId=0\n'
          '  taskId=8: com.a.b/.Main bounds=[0,0][0,10] userId=0 visible=true\n'
          r'  taskId=10: com.a.b/.Ma$in bounds=[0,0][10,10] userId=0 visible=true' '\n'
          '  taskId=11: com.a.b;reboot/.Main bounds=[0,0][10,10] userId=0 visible=true\n'
          '  taskId=12: com.a.b/.Main bounds=[-20,5][300,400] userId=0 visible=false\n'
          '  taskId= 13: com.a.b/.Main bounds=[0,0][10,10] userId=0 visible=true\n'
          '  taskId=0x10: com.a.b/.Main bounds=[0,0][10,10] userId=0 visible=true';
      final tasks = PhoneTaskParser.parseStackList(text);
      expect(tasks.map((t) => t.taskId), [12]);
      expect(tasks.first.bounds.width, 320);
    });
  });

  group('phone output parsers', () {
    test('scrcpy New display lines', () {
      final lines = fixture('scrcpy-new-display.txt').split('\n');
      expect(VirtualDisplayInfo.parse(lines[0]), const VirtualDisplayInfo(width: 1920, height: 1080, dpi: 160, displayId: 37));
      expect(VirtualDisplayInfo.parse(lines[2])?.displayId, 41);
      for (final bad in ['INFO: New display: 1920x1080 (id=3)', 'New display: 0x1080/160 (id=3)', 'New display: 1920x1080/160 (id=)', 'Renderer: metal']) {
        expect(VirtualDisplayInfo.parse(bad), isNull, reason: bad);
      }
    });

    test('launcher components for the requested package only', () {
      final blocks = fixture('resolve-activity.txt').split('priority=').skip(1).toList();
      final settings = 'priority=${blocks[0]}';
      final files = 'priority=${blocks[1]}';
      expect(LauncherComponent.parse(settings, 'com.android.settings'), 'com.android.settings/.Settings');
      expect(LauncherComponent.parse(files, 'com.android.filemanager'), 'com.android.filemanager/.FileManagerActivity');
      expect(LauncherComponent.parse(settings, 'com.android.filemanager'), isNull);
      expect(LauncherComponent.parse('No activity found', 'com.a.b'), isNull);
      expect(LauncherComponent.parse(r'com.a.b/.Main$Inner', 'com.a.b'), isNull);
    });

    test('display windowing mode replies', () {
      final lines = fixture('shell-replies.txt').split('\n').where((l) => l.startsWith('display windowing')).toList();
      expect(DisplayWindowingMode.parseReply(lines[0])?.mode, TaskWindowingMode.freeform);
      expect(DisplayWindowingMode.parseReply(lines[0])?.displayId, 50);
      expect(DisplayWindowingMode.parseReply(lines[1])?.mode, TaskWindowingMode.fullscreen);
      expect(DisplayWindowingMode.parseReply('Unknown command'), isNull);
    });

    test('virtual displays map to SurfaceFlinger ids (beyond Int64, kept as strings)', () {
      expect(SurfaceFlingerDisplays.parse(fixture('sf-layer-filters.txt'))[59], '11529215048342103914');
      final grep = SurfaceFlingerDisplays.parse(fixture('sf-displays-grep.txt'));
      expect(grep[91], '11529215047526643762');
      expect(grep[0], '4627039422300187648');
      expect(grep.length, 2);
    });

    test('media volume', () {
      expect(MediaVolume.parse(fixture('volume-get.txt')), const MediaVolume(level: 7, min: 0, max: 15));
      expect(MediaVolume.parse('java.lang.IllegalArgumentException: Unknown argument --adjust'), isNull);
      expect(MediaVolume.parse('[V] volume is 20 in range [0..15]'), isNull);
    });

    test('PNG probe checks the signature and IHDR', () {
      final png = <int>[
        ...PngProbe.signature, 0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52, 0, 0, 7, 128, 0, 0, 4, 56, 8, 6, 0, 0, 0, 1, 2, 3, 4, //
      ];
      expect(PngProbe.dimensions(png), (width: 1920, height: 1080));
      expect(PngProbe.dimensions(png.sublist(0, 20)), isNull);
      expect(PngProbe.dimensions([0, ...png.sublist(1)]), isNull);
    });
  });

  group('AndroidName', () {
    test('validates packages and components', () {
      expect(AndroidName.isValidComponent('com.android.settings/.Settings'), isTrue);
      expect(AndroidName.isValidComponent('com.conduit.companion/com.conduit.companion.DesktopActivity'), isTrue);
      for (final bad in [
        'com.android.settings', 'com.a/', '/.Main', 'com.a.b/.', 'com.a.b/..Main', 'com.a.b/.Ma in', //
        r'com.a.b/.Main$X', 'com.a.b/.Main;reboot', 'com.a.b/.Main/x', 'com/.Main', 'com.a.b/.9Main',
      ]) {
        expect(AndroidName.isValidComponent(bad), isFalse, reason: bad);
      }
      expect(AndroidName.packageOfComponent('com.a.b/.Main'), 'com.a.b');
      expect(AndroidName.isValidPackage('com.spotify.music'), isTrue);
      expect(AndroidName.isValidPackage('com..a'), isFalse);
      expect(AndroidName.isValidPackage('com.é.a'), isFalse);
    });
  });

  group('PhoneShellCommand', () {
    Matcher fails() => throwsA(isA<PhoneShellCommandFailure>());

    test('launch, focus and desktop use cmd activity', () {
      expect(PhoneShellCommand.launch(component: 'com.android.settings/.Settings', display: 37, windowingMode: DisplayWindowingMode.freeform),
          ['cmd', 'activity', 'start-activity', '--display', '37', '--windowingMode', '5', '-n', 'com.android.settings/.Settings']);
      expect(PhoneShellCommand.focus(component: 'com.a.b/.Main', display: 0), ['cmd', 'activity', 'start-activity', '--display', '0', '-n', 'com.a.b/.Main']);
      expect(PhoneShellCommand.showDesktop(display: 91).last, 'com.conduit.companion/.DesktopActivity');
    });

    test('batches resizes into one shell call', () {
      expect(PhoneShellCommand.resize([(taskId: 1093, bounds: r(0, 0, 960, 1080)), (taskId: 1094, bounds: r(960, 0, 1920, 1080))]), [
        'cmd', 'activity', 'task', 'resize', '1093', '0', '0', '960', '1080', ';', //
        'cmd', 'activity', 'task', 'resize', '1094', '960', '0', '1920', '1080',
      ]);
      expect(() => PhoneShellCommand.resize([]), fails());
      expect(() => PhoneShellCommand.resize(List.filled(17, (taskId: 5, bounds: r(0, 0, 960, 1080)))), fails());
      expect(() => PhoneShellCommand.resize([(taskId: 5, bounds: r(-10, 0, 100, 100))]), fails());
      expect(() => PhoneShellCommand.resize([(taskId: 0, bounds: r(0, 0, 960, 1080))]), fails());
    });

    test('rejects out-of-range ids and unsafe names', () {
      expect(() => PhoneShellCommand.close(rootTaskId: -1), fails());
      expect(() => PhoneShellCommand.key(NavigationKey.back, display: -2), fails());
      expect(() => PhoneShellCommand.setDisplayWindowingMode(display: 2147483648, mode: DisplayWindowingMode.freeform), fails());
      for (final bad in ['com.a.b/.Main;reboot', r'com.a.b/.Main $(id)', 'com.a.b', r'com.a.b/.Ma$in']) {
        expect(() => PhoneShellCommand.launch(component: bad, display: 3, windowingMode: DisplayWindowingMode.freeform), fails(), reason: bad);
      }
      expect(() => PhoneShellCommand.resolveLauncher(package: 'com.a;b'), fails());
      expect(() => PhoneShellCommand.putGlobal(GlobalSetting.enableFreeformSupport, -1), fails());
      expect(() => PhoneShellCommand.screencapExecOut('12; reboot'), fails());
    });

    test('other commands are exact', () {
      expect(PhoneShellCommand.close(rootTaskId: 1094), ['cmd', 'activity', 'stack', 'remove', '1094']);
      expect(PhoneShellCommand.makeResizeable(taskId: 7), ['cmd', 'activity', 'task', 'resizeable', '7', '2']);
      expect(PhoneShellCommand.key(NavigationKey.back, display: 37), ['input', '-d', '37', 'keyevent', '4']);
      expect(PhoneShellCommand.key(NavigationKey.home, display: 0), ['input', '-d', '0', 'keyevent', '3']);
      expect(PhoneShellCommand.key(NavigationKey.appSwitch, display: 0), ['input', '-d', '0', 'keyevent', '187']);
      expect(PhoneShellCommand.key(NavigationKey.volumeUp, display: 0), ['input', '-d', '0', 'keyevent', '24']);
      expect(PhoneShellCommand.key(NavigationKey.volumeDown, display: 5), ['input', '-d', '5', 'keyevent', '25']);
      expect(PhoneShellCommand.screencapMainDisplayExecOut, ['exec-out', 'screencap', '-p']);
      expect(PhoneShellCommand.setDisplayWindowingMode(display: 51, mode: DisplayWindowingMode.fullscreen), ['cmd', 'window', 'set-display-windowing-mode', '-d', '51', '1']);
      expect(PhoneShellCommand.getDisplayWindowingMode(display: 51), ['cmd', 'window', 'get-display-windowing-mode', '-d', '51']);
      expect(PhoneShellCommand.resolveLauncher(package: 'com.android.settings').last, 'com.android.settings');
      expect(PhoneShellCommand.getGlobal(GlobalSetting.enableFreeformSupport), ['settings', 'get', 'global', 'enable_freeform_support']);
      expect(PhoneShellCommand.putGlobal(GlobalSetting.enableFreeformSupport, 1), ['settings', 'put', 'global', 'enable_freeform_support', '1']);
      expect(PhoneShellCommand.deleteGlobal(GlobalSetting.enableFreeformSupport), ['settings', 'delete', 'global', 'enable_freeform_support']);
      expect(PhoneShellCommand.screencapExecOut('11529215047526643762'), ['exec-out', 'screencap', '-d', '11529215047526643762', '-p']);
      expect(PhoneShellCommand.volumeKey(up: false), ['input', 'keyevent', '25']);
      expect(PhoneShellCommand.displayPowerReset, ['cmd', 'display', 'power-reset', '0']);
      expect(PhoneShellCommand.startDesktop(display: 137),
          ['cmd', 'activity', 'start-activity', '--display', '137', '--activityType', '2', '-n', 'com.conduit.companion/.DesktopActivity']);
      expect(PhoneShellCommand.ignoreOrientationRequests(display: 137), ['cmd', 'window', 'set-ignore-orientation-request', '-d', '137', 'true']);
      expect(PhoneShellCommand.putGlobal(GlobalSetting.forceDesktopModeOnExternalDisplays, 0),
          ['settings', 'put', 'global', 'force_desktop_mode_on_external_displays', '0']);
      expect(() => PhoneShellCommand.startDesktop(display: -1), fails());
    });

    test('snapshot command carries the parser marker', () {
      expect(PhoneShellCommand.taskSnapshot.length, 1);
      expect(PhoneShellCommand.taskSnapshot[0].contains(PhoneTaskSnapshot.marker), isTrue);
      expect(PhoneShellCommand.taskSnapshot[0].contains('am '), isFalse);
    });

    test('launch with bounds uses the trampoline contract', () {
      expect(PhoneShellCommand.launchWithBounds(package: 'com.android.filemanager', display: 139), [
        'cmd', 'activity', 'start-activity', '--display', '139', '-n', 'com.conduit.companion/.DesktopLaunchActivity', //
        '--es', 'conduit.package', 'com.android.filemanager',
      ]);
      expect(PhoneShellCommand.launchWithBounds(package: 'org.mozilla.firefox', display: 139, bounds: r(0, 0, 1276, 1504)), [
        'cmd', 'activity', 'start-activity', '--display', '139', '-n', 'com.conduit.companion/.DesktopLaunchActivity', //
        '--es', 'conduit.package', 'org.mozilla.firefox',
        '--ei', 'conduit.left', '0', '--ei', 'conduit.top', '0', '--ei', 'conduit.right', '1276', '--ei', 'conduit.bottom', '1504',
      ]);
      expect(PhoneShellCommand.launchTrampolineComponent.replaceAll('/.', '/com.conduit.companion.'), PcModeTasks.launchTrampolineComponent);
    });

    test('focus launcher matches the trampoline intent shape', () {
      expect(PhoneShellCommand.focusLauncher(component: 'org.mozilla.firefox/org.mozilla.fenix.HomeActivity', display: 139), [
        'cmd', 'activity', 'start-activity', '--display', '139', '-a', 'android.intent.action.MAIN', //
        '-c', 'android.intent.category.LAUNCHER', '-n', 'org.mozilla.firefox/org.mozilla.fenix.HomeActivity',
      ]);
      expect(PhoneShellCommand.showDesktop(display: 91), ['cmd', 'activity', 'start-activity', '--display', '91', '-n', 'com.conduit.companion/.DesktopActivity']);
    });

    test('launch with bounds and focus launcher reject bad input', () {
      for (final bad in ['com.a;b', 'com', 'com..a', 'com.a/.B', '1com.a', 'com.a b', r'com.a$(id)', '']) {
        expect(() => PhoneShellCommand.launchWithBounds(package: bad, display: 139), fails(), reason: bad);
      }
      expect(() => PhoneShellCommand.launchWithBounds(package: 'org.mozilla.firefox', display: 139, bounds: r(-4, 0, 1276, 1504)), fails());
      expect(() => PhoneShellCommand.launchWithBounds(package: 'org.mozilla.firefox', display: 139, bounds: r(0, -1, 1276, 1504)), fails());
      for (final display in [-1, 2147483648]) {
        expect(() => PhoneShellCommand.launchWithBounds(package: 'org.mozilla.firefox', display: display), fails());
        expect(() => PhoneShellCommand.focusLauncher(component: 'com.a.b/.Main', display: display), fails());
      }
      for (final bad in ['com.a.b', 'com.a.b/.Main;reboot', r'com.a.b/.Ma$in', 'com.a.b/']) {
        expect(() => PhoneShellCommand.focusLauncher(component: bad, display: 139), fails(), reason: bad);
      }
    });

    test('desktopToFront raises bottom first and caps the batch', () {
      const target = RaiseTarget(component: 'com.a.b/.Main', taskId: 9);
      final tokens = PhoneShellCommand.desktopToFront(display: 5, raising: [target]);
      expect(tokens.sublist(0, 9), PhoneShellCommand.startDesktop(display: 5));
      expect(tokens[9], ';');
      expect(() => PhoneShellCommand.desktopToFront(display: 5, raising: List.filled(8, target)), fails());
      // A negative edge is not re-sent.
      expect(PhoneShellCommand.raise(RaiseTarget(component: 'com.a.b/.Main', taskId: 9, bounds: r(-5, 0, 100, 100)), display: 5).contains(';'), isFalse);
    });
  });

  group('PhoneSystemControls', () {
    test('router link cuts only on Wi-Fi off and airplane on', () {
      expect(PhoneSystemToggle.wifi.cutsWirelessLink(turningOn: false, phoneHotspot: false), isTrue);
      expect(PhoneSystemToggle.wifi.cutsWirelessLink(turningOn: true, phoneHotspot: false), isFalse);
      expect(PhoneSystemToggle.airplane.cutsWirelessLink(turningOn: true, phoneHotspot: false), isTrue);
      expect(PhoneSystemToggle.airplane.cutsWirelessLink(turningOn: false, phoneHotspot: false), isFalse);
    });

    test('hotspot link cuts on Wi-Fi either way', () {
      expect(PhoneSystemToggle.wifi.cutsWirelessLink(turningOn: true, phoneHotspot: true), isTrue);
      expect(PhoneSystemToggle.wifi.cutsWirelessLink(turningOn: false, phoneHotspot: true), isTrue);
      expect(PhoneSystemToggle.airplane.cutsWirelessLink(turningOn: true, phoneHotspot: true), isTrue);
    });

    test('other toggles never cut the link', () {
      for (final t in [PhoneSystemToggle.mobileData, PhoneSystemToggle.bluetooth, PhoneSystemToggle.doNotDisturb, PhoneSystemToggle.location]) {
        for (final on in [true, false]) {
          for (final hotspot in [true, false]) {
            expect(t.cutsWirelessLink(turningOn: on, phoneHotspot: hotspot), isFalse);
            expect(t.refusedOnHotspot(turningOn: on), isFalse);
          }
        }
      }
      expect(PhoneSystemToggle.wifi.refusedOnHotspot(turningOn: true), isTrue);
      expect(PhoneSystemToggle.wifi.refusedOnHotspot(turningOn: false), isTrue);
      expect(PhoneSystemToggle.airplane.refusedOnHotspot(turningOn: true), isTrue);
      expect(PhoneSystemToggle.airplane.refusedOnHotspot(turningOn: false), isFalse);
    });

    test('parses the read-back', () {
      final s = PhoneSystemState.parse('wifi_on=2\r\nmobile_data=1\nbluetooth_on=0\nairplane_mode_on=0\nmode_ringer=1\nzen_mode=0\nlocation=true\njunk\nwifi_on=x');
      expect(s.wifi, isNull); // the later unreadable line wins, as on the Mac
      expect(s.mobileData, isTrue);
      expect(s.bluetooth, isFalse);
      expect(s.airplane, isFalse);
      expect(s.ringer, PhoneRingerMode.vibrate);
      expect(s.doNotDisturb, isFalse);
      expect(s.location, isTrue);
      expect(PhoneRingerMode.normal.next, PhoneRingerMode.vibrate);
      expect(PhoneRingerMode.silent.next, PhoneRingerMode.normal);
      expect(PhoneSystemCommand.set(PhoneSystemToggle.doNotDisturb, on: true), ['cmd', 'notification', 'set_dnd', 'priority']);
      expect(PhoneSystemCommand.setRinger(PhoneRingerMode.silent), ['cmd', 'audio', 'set-ringer-mode', 'SILENT']);
      expect(QrScannerApps.pick({'com.android.camera', 'com.google.ar.lens'}), 'com.google.ar.lens');
      expect(QrScannerApps.pick({}), isNull);
    });

    test('hotspot link is the route host being the Wi-Fi gateway', () {
      expect(isPhoneHotspotLink(routeHost: '192.168.43.1', wifiGateway: '192.168.43.1'), isTrue);
      expect(isPhoneHotspotLink(routeHost: '172.18.4.54', wifiGateway: '172.18.0.1'), isFalse);
      expect(isPhoneHotspotLink(routeHost: null, wifiGateway: '10.0.0.1'), isFalse);
      expect(isPhoneHotspotLink(routeHost: '127.0.0.1', wifiGateway: '127.0.0.1'), isFalse);
    });
  });

  group('App Window fixtures', () {
    ({VirtualDisplayInfo display, TaskWindowingMode mode, PhoneTask settings}) capture(String name) {
      final lines = fixture(name).split('\n');
      final display = VirtualDisplayInfo.parse(lines[0])!;
      final reply = DisplayWindowingMode.parseReply(lines[1])!;
      expect(reply.displayId, display.displayId);
      final tasks = PhoneTaskSnapshot.parse(lines.skip(2).join('\n'));
      final settings = tasks.firstWhere((t) => t.package == 'com.android.settings' && t.displayId == display.displayId);
      return (display: display, mode: reply.mode, settings: settings);
    }

    test('display is phone-sized and opens freeform without the fix', () {
      final c = capture('app-window-freeform.txt');
      expect(c.display, const VirtualDisplayInfo(width: 1080, height: 2408, dpi: 396, displayId: 202));
      expect(c.mode, TaskWindowingMode.freeform);
      expect(c.settings.windowingMode, TaskWindowingMode.freeform);
      expect(c.settings.bounds, r(67, 67, 1013, 1131));
      expect(PhoneShellCommand.setDisplayWindowingMode(display: c.display.displayId, mode: DisplayWindowingMode.fullscreen),
          ['cmd', 'window', 'set-display-windowing-mode', '-d', '202', '1']);
    });

    test('with the fix the app fills the display', () {
      final before = capture('app-window-freeform.txt');
      final after = capture('app-window-fullscreen.txt');
      expect(after.mode, TaskWindowingMode.fullscreen);
      expect(after.settings.taskId, before.settings.taskId);
      expect(after.settings.windowingMode, TaskWindowingMode.fullscreen);
      expect(after.settings.bounds, r(0, 0, after.display.width, after.display.height));
      expect(after.settings.isVisible, isTrue);
      final tasks = PhoneTaskSnapshot.parse(fixture('app-window-fullscreen.txt').split('\n').skip(2).join('\n'));
      expect(PcModeTasks.windows(tasks, 176), isEmpty);
    });
  });
}
