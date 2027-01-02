import 'package:conduit_windows/theme/palette.dart';
import 'package:conduit_windows/theme/terminal_themes.dart';
import 'package:flutter_test/flutter_test.dart';

/// Reference values printed by the Mac app's own ThemeColor/ThemeRoles/TerminalTheme Swift code.
const _mac = {
  'Dracula': '#282A36 #3B3D47 #E2C5FF #000000 #D6ACFF #282A36 #F8F8F2 #C4C4C3 #909194 #FF6E6E #6D4048 #FFBEBE',
  'Gruvbox Dark': '#282828 #3A3834 #A8C0B7 #000000 #83A598 #282828 #EBDBB2 #BAAE90 #8A826D #FB4934 #6C332C #FDADA4',
  'Nord': '#2E3440 #3D434F #A7BDD4 #000000 #81A1C1 #2E3440 #D8DEE9 #AEB3BF #838994 #BF616A #5C424D #E2B8BC',
};

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  test('819 bundled themes load', () async {
    final themes = await BundledThemes.load();
    expect(themes.length, 819);
  });

  test('terminal roles match the Mac app exactly', () async {
    await BundledThemes.load();
    for (final e in _mac.entries) {
      final t = BundledThemes.byName(e.key)!;
      final p = terminalPalette(t, ThemeAccent.auto);
      final got = [p.surface, p.surfaceContainerHigh, p.primary, p.onPrimary, p.primaryContainer, p.onPrimaryContainer, p.onSurface, p.onSurfaceVariant, p.outline, p.error, p.errorContainer, p.onErrorContainer]
          .map(hexOf)
          .join(' ');
      expect(got, e.value, reason: e.key);
    }
  });
}
