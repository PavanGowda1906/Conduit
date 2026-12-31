"""The scripts that tell what the phone shows are the same on the Mac and on Linux, and the click rules of the
scrcpy patch do what the apps count on.

    python3 -m unittest discover -s scripts/tests
"""
import pathlib
import re
import subprocess
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]


def read(*parts):
    return ROOT.joinpath(*parts).read_text(encoding="utf-8")


def literals(code):
    """The string literals of a piece of Swift or Rust, joined, without comments."""
    code = "\n".join(l for l in code.splitlines() if not l.lstrip().startswith("//"))
    return "".join(re.findall(r'"((?:[^"\\]|\\.)*)"', code)).replace('\\"', '"').replace("\\\\", "\\")


class SameScripts(unittest.TestCase):
    swift = read("macos", "Conduit", "Helpers", "PhoneFront.swift").split("extension PhoneShellCommand {", 1)[1]
    rust = read("linux", "crates", "conduit-scrcpy", "src", "shell", "front.rs")

    def pair(self, name, rust_name):
        swift = self.swift.split(f"static let {name}", 1)[1].split("\n\n", 1)[0].split("\n}\n", 1)[0]
        rust = self.rust.split(rust_name, 1)[1].split("\n}\n", 1)[0]
        return literals(swift).replace(r"\(doubleTapSetting)", "vivo_dblclick_to_off_screen"), literals(rust)

    def test_each_script(self):
        for name, rust_name in (("watchFront", "pub fn watch_front"), ("homeInFront", "pub fn home_in_front"),
                                ("dismissLockScreen", "pub fn dismiss_lock_screen"), ("undoHomeLock", "pub fn undo_home_lock"), ("frontFunctions", "macro_rules! functions")):
            swift, rust = self.pair(name, rust_name)
            self.assertGreater(len(swift), 10, name)
            self.assertEqual(swift, rust, name)

    def test_the_hand_over(self):
        swift = read("macos", "Conduit", "Helpers", "HandOver.swift")
        rust = read("linux", "crates", "conduit-scrcpy", "src", "shell", "hand_over.rs")
        script = literals(swift.split("static let handOverScript", 1)[1].split("\n\n", 1)[0])
        self.assertGreater(len(script), 1500)
        self.assertEqual(script, literals(rust.split("const SCRIPT", 1)[1].split("\n);", 1)[0]))
        self.assertEqual(subprocess.run(["sh", "-n", "-c", script]).returncode, 0)
        words = literals(rust.split("pub fn message", 1)[1].split("\n}\n", 1)[0])
        for said in re.findall(r"[A-Z][a-z' ]{12,}[.]", literals(swift.split("func message(", 1)[1].split("func target", 1)[0])):
            self.assertIn(said, words)

    def test_the_app_in_front(self):
        swift = read("macos", "Conduit", "Helpers", "PhoneShellCommand.swift")
        apps = literals(swift.split("static let openApps", 1)[1].split("\n    ]\n", 1)[0])
        self.assertGreater(len(apps), 60)
        self.assertEqual(apps, literals(self.rust.split("macro_rules! open_apps", 1)[1].split("\n}\n", 1)[0]))
        asked = literals(swift.split("static let appInFront", 1)[1].split("\n    ]\n", 1)[0].replace("openApps[0]", ""))
        for name, mark in re.findall(r'let (\w+Mark) = "(@@[\w-]+@@)"', read("macos", "Conduit", "Helpers", "ContinueHere.swift")):
            asked = asked.replace(rf"\(ContinueHere.{name})", mark)
        self.assertEqual(asked, literals(self.rust.split("pub fn app_in_front", 1)[1].split("\n}\n", 1)[0]))
        self.assertEqual(subprocess.run(["sh", "-n", "-c", asked + apps]).returncode, 0)

    def test_no_awk_and_no_name_leaves_the_phone(self):
        script = "".join(self.pair(n, r)[0] for n, r in (("watchFront", "pub fn watch_front"), ("frontFunctions", "macro_rules! functions")))
        self.assertNotIn("awk", script)
        said = set(re.findall(r'echo ("[^"]*"|[$\w]+)', script))
        # The window's number and name, which `front` only compares and asks about.
        self.assertEqual(said, {"$N", "ASLEEP", '"${a##*\\{} ${c%\\}}"', "HOME", "HIDDEN", "AWAY", "LOCKED", '"${P:-AWAY}"'})


class SameWords(unittest.TestCase):
    """What the two apps say about a broken screen and a PIN."""

    @staticmethod
    def plain(text):
        text = re.sub(r"\\\n\s*", "", text)
        for mac, linux in (("this Mac", "this computer"), ("press Return", "press Enter"), ("type it on this computer", "type it here"),
                           ("Type it on this computer", "Type it here")):
            text = text.replace(mac, linux)
        return text

    def test_the_guide_for_a_broken_screen(self):
        swift = read("macos", "Conduit", "Helpers", "FirstSteps.swift")
        swift = swift.split("static let brokenTitle", 1)[1].split("// MARK", 1)[0]
        rust = read("linux", "crates", "conduit-scrcpy", "src", "first_steps.rs")
        rust = rust.split("pub const BROKEN_TITLE", 1)[1].split("///", 1)[0]
        self.assertGreater(len(literals(swift)), 900)
        self.assertEqual(self.plain(literals(swift)), self.plain(literals(re.sub(r"\\\n\s*", "", rust))))

    def test_continue_here(self):
        def words(code):
            code = code.replace(r"\(app)", "{app}")
            return sorted(s for s in re.findall(r'"([^"\n]*)"', code) if re.match(r"([A-Z{]).* ", s) and "::" not in s)
        swift = read("macos", "Conduit", "Helpers", "ContinueHere.swift")
        rust = read("linux", "crates", "conduit-scrcpy", "src", "continue_here.rs").split("mod tests", 1)[0]
        mac = words(self.plain(swift))
        self.assertGreater(len(mac), 18)
        # Where to switch the connection on is said by the Mac's controller.
        no_way = "Plug in the cable, or turn on Screen over Wi-Fi in Settings"
        self.assertIn(no_way, read("macos", "Conduit", "ContinueHereController.swift"))
        linux = [w for w in words(rust) if w != no_way and not w.startswith(("RunningApp(", "RootTask ", "Stack "))]
        self.assertEqual([w for w in mac if not w.startswith(("RootTask ", "Stack "))], linux)

    def test_people_to_call(self):
        def words(code):
            return sorted(s for s in re.findall(r'"([^"\n]*)"', code) if re.match(r"[A-Z].* ", s))
        mac = words(read("macos", "Conduit", "Helpers", "ContactSearch.swift"))
        self.assertGreater(len(mac), 9)
        self.assertEqual(mac, words(read("linux", "crates", "conduit-scrcpy", "src", "contact_search.rs").split("mod tests", 1)[0]))
        asks = literals(read("macos", "Conduit", "Helpers", "PhoneShellCommand.swift").split("func askForContacts", 1)[1].split("}", 1)[0])
        self.assertIn(".AskForContacts", asks)
        self.assertEqual(asks, literals(read("linux", "crates", "conduit-scrcpy", "src", "shell.rs").split("pub fn ask_for_contacts", 1)[1].split("}", 1)[0]))
        # The names on the phone that the words above send people to.
        self.assertIn('"Contacts for calls"', read("android", "app", "src", "main", "java", "com", "conduit", "companion", "ui", "CompanionStatus.kt"))
        self.assertIn('android:name=".AskForContacts"', read("android", "app", "src", "main", "AndroidManifest.xml"))

    def test_a_page_that_hides_itself(self):
        swift = read("macos", "Conduit", "Helpers", "PhoneFront.swift").split("static let hiddenDetail", 1)[1].split("public", 1)[0]
        rust = read("linux", "crates", "conduit-scrcpy", "src", "front.rs").split("pub const HIDDEN", 1)[1].split("pub const", 1)[0]
        self.assertGreater(len(literals(swift)), 80)
        self.assertTrue(literals(re.sub(r"\\\n\s*", "", rust)).endswith(literals(swift)))

    def test_the_pin(self):
        swift = read("macos", "Conduit", "Helpers", "PhoneFront.swift").split("static let pinDetail", 1)[1].split("public", 1)[0]
        rust = read("linux", "crates", "conduit-scrcpy", "src", "front.rs").split("pub const PIN", 1)[1].split("pub const", 1)[0]
        self.assertTrue(self.plain(literals(re.sub(r"\\\n\s*", "", rust))).endswith(self.plain(literals(swift))))


class HomeClicks(unittest.TestCase):
    """The C code of scripts/scrcpy-home-click.patch, run against clicks."""

    def test_which_clicks_stay_here(self):
        patch = read("scripts", "scrcpy-home-click.patch")
        build = read("scripts", "build-scrcpy.sh")
        self.assertIn('"$ROOT/scripts/scrcpy-home-click.patch"', build)
        self.assertGreater(build.index("/scrcpy-home-click.patch\""), build.index("/scrcpy-double-click.patch\""))
        self.assertIn('variable = "CONDUIT_PHONE_FRONT"', read("macos", "Conduit", "Helpers", "PhoneFront.swift"))
        hunk = next(h for h in patch.split("\n@@ ") if "sc_click_stays_here(struct" in h).split("\n", 1)[1]
        new = "\n".join(l[1:] for l in hunk.splitlines() if l[:1] in "+ ")
        code = "static char\nsc_phone_front" + new.split("static char\nsc_phone_front", 1)[1].rsplit("static void", 1)[0]
        program = r"""
#include <fcntl.h>
#include <math.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>
typedef uint64_t Uint64;
typedef struct { int type, button; float x, y; Uint64 timestamp; } SDL_MouseButtonEvent;
enum { SDL_BUTTON_LEFT = 1, SDL_EVENT_MOUSE_BUTTON_DOWN = 1, AKEYCODE_WAKEUP = 224, SC_ACTION_DOWN, SC_ACTION_UP };
struct sc_input_manager { int woke; };
#define SDL_max(a, b) ((a) > (b) ? (a) : (b))
#define SDL_fabsf fabsf
#define SDL_MS_TO_NS(ms) ((Uint64) (ms) * 1000000)
#define LOGI(...) ((void) 0)
#define send_keycode(im, key, action, name) ((im)->woke += (key) == 224 && (action) == SC_ACTION_DOWN)
""" + code + r"""
static struct sc_input_manager im;
// 'x' stays here, '.' goes to the phone; an odd one: only half of it did
static void click(int ms, int lasts, float x, float to, bool plain) {
    SDL_MouseButtonEvent e = {1, 1, x, 100, SDL_MS_TO_NS(ms)};
    bool down = sc_click_stays_here(&im, &e, plain);
    e = (SDL_MouseButtonEvent) {0, 1, to, 100, SDL_MS_TO_NS(ms + lasts)};
    bool up = sc_click_stays_here(&im, &e, plain);
    putchar(down != up ? '?' : down ? 'x' : '.');
}
static void front(const char *c) {
    FILE *f = fopen(getenv("CONDUIT_PHONE_FRONT"), "w");
    fputs(c, f);
    fclose(f);
}
int main(void) {
    int t = 1000;
#define CLICKS(...) do { int at[] = {__VA_ARGS__}; t += 10000; \
    for (unsigned i = 0; i < sizeof at / sizeof *at; ++i) click(t + at[i], 60, 50, 50, true); putchar(' '); } while (0)
    CLICKS(0, 200); // nothing known
    front("-"); CLICKS(0, 200); // an app
    front("H"); CLICKS(0, 200); CLICKS(0, 200, 400); CLICKS(0, 409, 900);
    t += 10000; click(t, 60, 50, 50, true); click(t + 200, 60, 140, 140, true); putchar(' '); // a little apart
    t += 10000; click(t, 60, 50, 50, true); click(t + 200, 60, 160, 160, true); putchar(' '); // two icons
    t += 10000; click(t, 100, 50, 90, true); click(t + 200, 60, 50, 50, true); putchar(' '); // a swipe first
    t += 10000; click(t, 400, 50, 50, true); click(t + 500, 60, 50, 50, true); putchar(' '); // a long press first
    t += 10000; click(t, 60, 50, 50, false); click(t + 200, 60, 50, 50, false); putchar(' '); // Ctrl: a pinch
    front("S"); CLICKS(0, 1000); printf("%d ", im.woke);
    front(""); CLICKS(0, 200);
    return 0;
}
"""
        with tempfile.TemporaryDirectory() as d:
            d = pathlib.Path(d)
            (d / "t.c").write_text(program, encoding="utf-8")
            subprocess.run(["cc", "-std=c11", "-D_GNU_SOURCE", "-o", str(d / "t"), str(d / "t.c"), "-lm"], check=True)
            out = subprocess.run([str(d / "t")], env={"CONDUIT_PHONE_FRONT": str(d / "front")}, capture_output=True, text=True, check=True)
        self.assertEqual(out.stdout.split(), ["..", "..", ".x", ".xx", ".x.", ".x", "..", "..", "..", "..", "xx", "2", ".."])


if __name__ == "__main__":
    unittest.main()
