"""Tests for the icon scanner in scripts/build-android-symbols.py (no fontTools needed).

Run: python3 -m unittest discover -s scripts/tests
"""
import importlib.util
import os
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = os.path.join(os.path.dirname(HERE), "build-android-symbols.py")
_spec = importlib.util.spec_from_file_location("build_android_symbols", SCRIPT)
sym = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(sym)

DECLS = '''
@Composable
fun PixelIcon(name: String, tint: Color, modifier: Modifier = Modifier, size: Dp = 20.dp) {}
@Composable
fun PixelPillButton(label: String, modifier: Modifier = Modifier, icon: String? = null, onClick: () -> Unit) {}
fun CircleBadge(icon: String, highlighted: Boolean) {}
data class MenuItem(val label: String, val icon: String, val onClick: () -> Unit)
enum class Destination(val label: String, val icon: String) {
    Home("Home", "home"),
    Access("Access", "shield"),
    ;
    val x = Other("Not", "not_an_icon")
}
'''

USES = '''
fun screen(torch: Boolean) {
    PixelIcon("info", tint = p.primary)
    PixelIcon(name = "wifi", tint = p.primary)
    PixelIcon(if (torch) "flashlight_on" else "flashlight_off", tint = c)
    PixelPillButton("Allow camera", icon = "photo_camera", onClick = {})
    PixelPillButton("Label only", onClick = {})
    CircleBadge("laptop_mac", highlighted = true)
    MenuItem("Unpair", "link_off") { }
    // PixelIcon("commented_out", tint = c)
    PixelIcon("$dynamic", tint = c)
    Text("Not an icon")
}
'''


class ScannerTest(unittest.TestCase):
    def scan(self, *sources):
        return sym.scan_sources({f"F{i}.kt": sym.strip_comments(s) for i, s in enumerate(sources)})

    def test_finds_icon_arguments_in_every_call_form(self):
        found = self.scan(DECLS, USES)
        self.assertEqual(
            sorted(found),
            sorted(["info", "wifi", "flashlight_on", "flashlight_off", "photo_camera", "laptop_mac",
                    "link_off", "home", "shield"]),
        )

    def test_ignores_labels_comments_and_templates(self):
        found = self.scan(DECLS, USES)
        for name in ["Allow camera", "Label only", "commented_out", "Not an icon", "Unpair", "not_an_icon", "Home"]:
            self.assertNotIn(name, found)

    def test_reports_location(self):
        found = self.scan(DECLS, USES)
        self.assertEqual(found["laptop_mac"], ["F1.kt:8"])

    def test_missing_report_names_unknown_icons(self):
        found = self.scan(DECLS, USES)
        report = sym.missing_report(found, set(found) - {"wifi"})
        self.assertEqual(len(report), 1)
        self.assertIn("wifi", report[0])
        self.assertEqual(sym.missing_report(found, set(found)), [])

    def test_wanted_is_union_with_icons_list(self):
        wanted = sym.wanted_icons({"brand_new_icon": ["X.kt:1"]})
        self.assertIn("brand_new_icon", wanted)
        self.assertTrue(set(sym.ICONS) <= set(wanted))

    def test_a_name_in_the_table_without_a_glyph_is_not_bundled(self):
        """The table can be ahead of the font: the app then draws an empty box (it did, for "bluetooth")."""
        with tempfile.NamedTemporaryFile("w", suffix=".kt", encoding="utf-8") as table:
            table.write('    "home" to \'\\ue88a\',\n    "nothing_there" to \'\\ue001\',\n')
            table.flush()
            drawn = sym.font_codepoints()
            self.assertIn(0xE88A, drawn)
            self.assertNotIn(0xE001, drawn)
            self.assertEqual(sym.bundled_codepoints(table.name), {"home"})

    def test_repository_icons_are_all_bundled(self):
        """The real Kotlin sources reference only icons present in the bundled subset font."""
        scanned = sym.scan_kotlin_icons()
        self.assertGreater(len(scanned), 20)
        referenced = {n: scanned.get(n, ["ICONS"]) for n in sym.wanted_icons(scanned)}
        self.assertEqual(sym.missing_report(referenced, sym.bundled_codepoints()), [])


if __name__ == "__main__":
    unittest.main()
