import 'package:conduit_windows/app/env.dart';
import 'package:conduit_windows/app/files_store.dart';
import 'package:conduit_windows/theme/palette.dart';
import 'package:conduit_windows/theme/pixel_theme.dart';
import 'package:conduit_windows/ui/screens/files/files_common.dart';
import 'package:conduit_windows/ui/screens/files_screen.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart' show MaterialApp;

/// Disconnected-state rendering only: nothing here reaches the Rust library.
void main() {
  Future<AppEnv> pump(WidgetTester tester) async {
    tester.view.physicalSize = const Size(1120, 740);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final env = AppEnv();
    await tester.pumpWidget(
      AppEnvScope(
        env: env,
        child: MaterialApp(
          builder: (context, child) => PixelTheme(palette: PixelPalette.pixelBlueDark, child: child!),
          home: const FilesScreen(),
        ),
      ),
    );
    await tester.pump();
    return env;
  }

  testWidgets('Browse tab while disconnected', (tester) async {
    await pump(tester);
    expect(find.text('Files'), findsOneWidget);
    expect(find.text('Connect your phone to browse storage'), findsOneWidget);
    expect(find.text('Privacy Blur'), findsOneWidget);
    expect(find.text('Transfer History'), findsOneWidget);
    expect(find.text('Mount'), findsOneWidget);
    for (final t in FilesTab.values) {
      expect(find.text(t.title), findsOneWidget);
    }
    expect(find.text('Phone'), findsOneWidget);
    expect(find.text('Search files…'), findsOneWidget);
    expect(find.text('Name'), findsOneWidget);
    expect(find.text('Phone Not Connected'), findsOneWidget);
    expect(find.text('Connect your phone from Home to browse its storage.'), findsOneWidget);
    // FABs only when connected.
    expect(find.text('Upload'), findsNothing);
    expect(tester.takeException(), isNull);
  });

  testWidgets('Media tab and Privacy Blur while disconnected', (tester) async {
    final env = await pump(tester);
    await tester.tap(find.text('Images'));
    await tester.pumpAndSettle();
    expect(env.files.tab, FilesTab.images);
    expect(find.text('Connect your phone to browse media.'), findsOneWidget);
    expect(find.text('Name'), findsNothing);

    await tester.tap(find.text('Privacy Blur'));
    await tester.pumpAndSettle();
    expect(env.files.privacyBlur, isTrue);

    await tester.enterText(find.byType(EditableText), 'abc');
    await tester.pump(const Duration(milliseconds: 300));
    expect(env.files.filter, 'abc');
    expect(tester.takeException(), isNull);
  });

  test('helpers', () {
    expect(adaptiveColumns(152), (1, 152.0));
    expect(adaptiveColumns(400).$1, 2);
    expect(adaptiveColumns(400).$2, 193.0);
    expect(adaptiveColumns(1064).$1, 6);
    expect(adaptiveColumns(150).$1, 1);
    expect(fileIconName('image/jpeg'), 'photo');
    expect(fileIconName('application/pdf'), 'picture_as_pdf');
    expect(fileIconName('application/zip'), 'folder_zip');
    expect(fileIconName('application/octet-stream'), 'description');
    expect(mediumDateTime(DateTime(2026, 12, 6, 15, 41)), 'Dec 6, 2026 at 3:41 PM');
    expect(lastPathComponent('/DCIM/Camera/a.jpg'), 'a.jpg');
    expect(lastPathComponent(r'C:\Users\x\b.png'), 'b.png');
  });

  test('toggleSort follows the Mac', () {
    final s = FilesStore();
    s.toggleSort(SortKey.name);
    expect((s.sortKey, s.ascending), (SortKey.name, false));
    s.toggleSort(SortKey.size);
    expect((s.sortKey, s.ascending), (SortKey.size, true));
    s.dispose();
  });
}
