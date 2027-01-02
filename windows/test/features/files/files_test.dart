import 'package:conduit_windows/bridge/conduit_api.dart';
import 'package:conduit_windows/features/files/files_common.dart';
import 'package:conduit_windows/features/files/files_page.dart';
import 'package:conduit_windows/features/settings/sections/files_section.dart';
import 'package:conduit_windows/features/settings/settings_page.dart';
import 'package:conduit_windows/shell/conduit_shell.dart';
import 'package:conduit_windows/shell/sections.dart';
import 'package:conduit_windows/ui/pixel/controls.dart';
import 'package:flutter/widgets.dart' hide ClipboardStatus;
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart' show TextField;

import '../../support/harness.dart';

Future<AppHarness> openFiles(WidgetTester t, {String scenario = 'demo', Size size = const Size(1280, 820)}) async {
  final h = await pumpConduit(t, scenario: scenario, size: size);
  h.shell(t).go(ShellSection.files);
  await settle(t);
  return h;
}

Finder row(String name) => find.bySemanticsLabel(RegExp('^${RegExp.escape(name)}, (folder|picture|video|audio|document|file)\$'));

Future<void> tapRow(WidgetTester t, String name) async {
  await t.tap(row(name).first);
  await settle(t);
}

Future<void> menu(WidgetTester t, String name, String item) async {
  await t.tap(find.bySemanticsLabel('More for $name'));
  await settle(t);
  await t.tap(find.text(item).last);
  await settle(t);
}

/// Advances the fake's clock in 100 ms steps (its 10 Hz transfer ticks) and pumps.
Future<void> run(WidgetTester t, AppHarness h, Duration d) async {
  for (var i = 0; i < d.inMilliseconds ~/ 100; i++) {
    h.api.advance(const Duration(milliseconds: 100));
    await t.pump();
  }
  await settle(t);
}

void main() {
  group('rules', () {
    test('protected roots, names, incoming folder, safe local path', () {
      for (final p in ['/', '/sdcard', '/sdcard/', '//storage', '/storage/emulated/0']) {
        expect(isProtectedPath(p), isTrue, reason: p);
      }
      expect(isProtectedPath('/sdcard/DCIM'), isFalse);
      expect(nameProblem(''), isNotNull);
      expect(nameProblem('a/b'), isNotNull);
      expect(nameProblem('..'), isNotNull);
      expect(nameProblem('x' * 256), isNotNull);
      expect(nameProblem('Holiday 2026'), isNull);
      expect(incomingFolderProblem('/sdcard/Download/Conduit'), isNull);
      for (final bad in ['', '/sdcard', '/sdcard/../etc', 'sdcard/x', '/storage/x', r'\sdcard\x', '/data/local']) {
        expect(incomingFolderProblem(bad), isNotNull, reason: bad);
      }
      expect(safeLocalPath(r'C:\Users\Me\Downloads\invoice.pdf.exe. '), r'C:\Users\Me\Downloads\invoice.pdf.exe');
      expect(safeLocalPath(r'C:\Users\Me\CON.txt'), r'C:\Users\Me\_CON.txt');
      expect(baseName('/sdcard/DCIM/Camera/IMG_0001.jpg'), 'IMG_0001.jpg');
      expect(baseName(r'C:\Demo\Documents\slides.pdf'), 'slides.pdf');
    });
  });

  testWidgets('browse: roots, folders, breadcrumbs and Up', (t) async {
    await openFiles(t);
    expect(find.byType(FilesPage), findsOneWidget);
    for (final r in ['Phone storage', 'Camera', 'Downloads']) {
      expect(find.bySemanticsLabel(r), findsWidgets);
    }
    expect(row('DCIM'), findsOneWidget);
    await tapRow(t, 'DCIM');
    await tapRow(t, 'Camera');
    expect(row('IMG_0001.jpg'), findsOneWidget);
    expect(find.bySemanticsLabel('Camera, current folder'), findsOneWidget);
    expect(find.bySemanticsLabel('Phone storage'), findsNWidgets(2));
    await t.tap(find.bySemanticsLabel('DCIM'));
    await settle(t);
    expect(row('Camera'), findsOneWidget);
    await t.tap(find.bySemanticsLabel('Up one folder'));
    await settle(t);
    expect(row('Music'), findsOneWidget);
    await t.tap(find.bySemanticsLabel('Downloads'));
    await settle(t);
    expect(row('manual.pdf'), findsOneWidget);
    expect(find.bySemanticsLabel('Download, current folder'), findsOneWidget);
  });

  testWidgets('kind filters and the picture grid with thumbnails', (t) async {
    final h = await openFiles(t);
    await tapRow(t, 'DCIM');
    await tapRow(t, 'Camera');
    await t.tap(find.bySemanticsLabel('Pictures'));
    await settle(t);
    expect(row('IMG_0001.jpg'), findsOneWidget);
    expect(row('VID_0003.mp4'), findsNothing);
    expect(h.api.calls.where((c) => c == 'thumbnail').length, 2);
    await t.tap(find.bySemanticsLabel('Audio'));
    await settle(t);
    expect(find.text('No audio here'), findsOneWidget);
  });

  testWidgets('empty folder (filesEmpty)', (t) async {
    await openFiles(t, scenario: 'filesEmpty');
    expect(find.text('This folder is empty'), findsOneWidget);
  });

  testWidgets('permission denied says how to fix it', (t) async {
    await openFiles(t, scenario: 'filesPermissionDenied');
    expect(find.text('Conduit cannot read the phone’s storage'), findsOneWidget);
    expect(find.textContaining('All Files Access'), findsOneWidget);
    expect(find.bySemanticsLabel('Retry'), findsOneWidget);
  });

  testWidgets('offline shows the connect state', (t) async {
    await openFiles(t, scenario: 'pairedOffline');
    expect(find.text('Phone not connected'), findsOneWidget);
    expect(find.bySemanticsLabel('Upload'), findsOneWidget);
  });

  testWidgets('search under the current folder, debounced', (t) async {
    final h = await openFiles(t);
    await t.enterText(find.byType(TextField), 'img');
    await t.pump(const Duration(milliseconds: 100));
    expect(h.api.calls.contains('searchFiles'), isFalse);
    await t.pump(const Duration(milliseconds: 300));
    await settle(t);
    expect(h.api.calls.where((c) => c == 'searchFiles').length, 1);
    expect(row('IMG_0001.jpg'), findsOneWidget);
    expect(row('IMG_0002.jpg'), findsOneWidget);
    await t.enterText(find.byType(TextField), 'zzz');
    await t.pump(const Duration(milliseconds: 400));
    await settle(t);
    expect(find.text('No matches'), findsOneWidget);
    await t.tap(find.bySemanticsLabel('Clear search'));
    await settle(t);
    expect(row('DCIM'), findsOneWidget);
  });

  testWidgets('new folder validates the name and creates it', (t) async {
    final h = await openFiles(t);
    await t.tap(find.bySemanticsLabel('New folder'));
    await settle(t);
    await t.enterText(find.byType(TextField).last, 'a/b');
    await t.pump();
    expect(find.text('A name cannot contain /.'), findsOneWidget);
    await t.enterText(find.byType(TextField).last, 'Trips');
    await t.pump();
    await t.tap(find.bySemanticsLabel('Create'));
    await settle(t);
    expect(h.api.calls, contains('createDirectory'));
    expect(row('Trips'), findsOneWidget);
    expect(find.text('Folder created'), findsOneWidget);
  });

  testWidgets('rename and delete with confirmation', (t) async {
    final h = await openFiles(t);
    await tapRow(t, 'Documents');
    await menu(t, 'notes.txt', 'Rename…');
    await t.enterText(find.byType(TextField).last, 'todo.txt');
    await t.tap(find.bySemanticsLabel('Rename'));
    await settle(t);
    expect(row('todo.txt'), findsOneWidget);
    expect(row('notes.txt'), findsNothing);

    await menu(t, 'budget.xlsx', 'Delete…');
    expect(find.text('Delete “budget.xlsx”?'), findsOneWidget);
    await t.tap(find.bySemanticsLabel('Cancel'));
    await settle(t);
    expect(h.api.calls.contains('deletePath'), isFalse);
    expect(row('budget.xlsx'), findsOneWidget);

    await menu(t, 'budget.xlsx', 'Delete…');
    await t.tap(find.bySemanticsLabel('Delete'));
    await settle(t);
    expect(h.api.calls, contains('deletePath'));
    expect(row('budget.xlsx'), findsNothing);
  });

  testWidgets('delete without asking when Ask before deleting is off', (t) async {
    final h = await openFiles(t);
    await h.api.updateSettings(const SettingsPatch(files: FileSettingsPatch(confirmDelete: false)));
    await settle(t);
    await tapRow(t, 'Documents');
    await menu(t, 'notes.txt', 'Delete…');
    expect(find.text('Delete “notes.txt”?'), findsNothing);
    expect(row('notes.txt'), findsNothing);
  });

  testWidgets('a refusal from the phone (protected path) is shown honestly and changes nothing', (t) async {
    final h = await openFiles(t);
    h.api.failNext('deletePath', FailureCode.permissionDenied);
    await menu(t, 'Music', 'Delete…');
    expect(find.textContaining('everything in it'), findsOneWidget);
    await t.tap(find.bySemanticsLabel('Delete'));
    await settle(t);
    expect(find.text('Not allowed'), findsOneWidget);
    expect(row('Music'), findsOneWidget);
    // The core refuses the protected roots themselves.
    await expectLater(h.api.deletePath('/sdcard'), throwsA(isA<ConduitFailure>().having((f) => f.code, 'code', FailureCode.permissionDenied)));
    await expectLater(h.api.renamePath('/sdcard', '/sdcard2'), throwsA(isA<ConduitFailure>()));
  });

  testWidgets('download: save dialog, a safe name, progress to done', (t) async {
    final h = await openFiles(t);
    await tapRow(t, 'Download');
    await t.tap(find.bySemanticsLabel('Download').last);
    await settle(t);
    expect(h.api.calls, containsAllInOrder(['pickSaveFile', 'enqueueDownload']));
    expect(find.text('Transfers'), findsWidgets);
    expect(find.bySemanticsLabel(RegExp(r'^manual\.pdf, download, .*of')), findsOneWidget);
    await run(t, h, const Duration(seconds: 3));
    expect(find.bySemanticsLabel(RegExp(r'^manual\.pdf, download, Saved')), findsOneWidget);
    expect(find.textContaining(r'C:\'), findsNothing);
  });

  testWidgets('download cancelled in the save dialog starts nothing', (t) async {
    final h = await openFiles(t);
    h.api.nextPickedFolder = null;
    await tapRow(t, 'Download');
    await t.tap(find.bySemanticsLabel('Download').last);
    await settle(t);
    expect(h.api.calls.contains('enqueueDownload'), isFalse);
  });

  testWidgets('upload into the current folder; the file appears when done', (t) async {
    final h = await openFiles(t);
    await tapRow(t, 'Documents');
    await t.tap(find.bySemanticsLabel('Upload'));
    await settle(t);
    expect(h.api.calls.where((c) => c == 'enqueueUpload').length, 2);
    expect(find.text('2 uploads started'), findsOneWidget);
    expect(find.bySemanticsLabel(RegExp(r'^slides\.pdf, upload, ')), findsOneWidget);
    await run(t, h, const Duration(seconds: 3));
    expect(find.bySemanticsLabel(RegExp(r'^slides\.pdf, upload, Sent')), findsOneWidget);
    expect(row('slides.pdf'), findsOneWidget);
    expect(row('photo.jpg'), findsOneWidget);
    expect(find.textContaining('Demo'), findsNothing);
  });

  testWidgets('transfers: cancel, failure, clear history (transfersRunning)', (t) async {
    final h = await openFiles(t, scenario: 'transfersRunning');
    expect(find.text('Transfers · 3'), findsOneWidget);
    await t.tap(find.bySemanticsLabel('Cancel IMG_0001.jpg'));
    await settle(t);
    expect(find.bySemanticsLabel(RegExp(r'^IMG_0001\.jpg, download, Cancelled')), findsOneWidget);
    await run(t, h, const Duration(seconds: 2));
    expect(find.bySemanticsLabel(RegExp(r'^slides\.pdf, upload, Failed: The phone is not connected')), findsOneWidget);
    // Started before this window opened, so there is nothing to retry with.
    expect(find.bySemanticsLabel('Retry slides.pdf'), findsNothing);
    await t.tap(find.bySemanticsLabel('Clear'));
    await settle(t);
    expect(find.bySemanticsLabel(RegExp(r'^slides\.pdf, upload')), findsNothing);
    expect(find.bySemanticsLabel(RegExp(r'^notes\.txt, download')), findsNothing);
    expect(find.bySemanticsLabel(RegExp(r'^clip\.mp4, download, ')), findsOneWidget);
  });

  testWidgets('a download started here can be cancelled; cancelled ones offer no retry', (t) async {
    final h = await openFiles(t);
    await tapRow(t, 'Download');
    await t.tap(find.bySemanticsLabel('Download').last);
    await settle(t);
    expect(h.api.calls, contains('enqueueDownload'));
    await t.tap(find.bySemanticsLabel('Cancel manual.pdf'));
    await settle(t);
    expect(find.bySemanticsLabel('Retry manual.pdf'), findsNothing);
  });

  testWidgets('settings: incoming folder is validated and saved; confirm delete toggles', (t) async {
    final h = await pumpConduit(t);
    h.shell(t).openSettings(SettingsSectionId.files);
    await settle(t);
    expect(find.byType(FilesSettingsSection), findsOneWidget);
    await t.enterText(find.byType(TextField), '/data/local');
    await t.pump();
    expect(find.textContaining('must be inside /sdcard'), findsWidgets);
    await t.tap(find.bySemanticsLabel('Save'), warnIfMissed: false);
    await settle(t);
    expect((await h.api.getSettings()).files.incomingFolder, '/sdcard/Download/Conduit');
    await t.enterText(find.byType(TextField), '/sdcard/Inbox/');
    await t.pump();
    await t.tap(find.bySemanticsLabel('Save'));
    await settle(t);
    expect((await h.api.getSettings()).files.incomingFolder, '/sdcard/Inbox');
    await t.tap(find.byType(PixelSwitch));
    await settle(t);
    expect((await h.api.getSettings()).files.confirmDelete, isFalse);
  });

  group('goldens', () {
    for (final (name, look) in [('pixel', AppLook.pixel), ('glass', AppLook.liquidGlass)]) {
      for (final scenario in ['demo', 'filesEmpty']) {
        testWidgets('files $scenario, $name', (t) async {
          final h = await openFiles(t, scenario: scenario);
          await h.api.updateSettings(SettingsPatch(appearance: AppearanceSettingsPatch(look: look)));
          await settle(t);
          await expectLater(find.byType(ConduitShell), matchesGoldenFile('goldens/files_${scenario}_$name.png'));
        });
      }
    }
  });
}
