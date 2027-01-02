"""The makers' own words are in the Mac app and in the Linux app: they must stay the same.

Run: python3 -m unittest discover -s scripts/tests
"""
import os
import re
import unittest

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SWIFT = os.path.join(ROOT, "macos/Conduit/Helpers/PhoneMaker.swift")
RUST = os.path.join(ROOT, "linux/crates/conduit-scrcpy/src/phone_maker.rs")
PHONE = os.path.join(ROOT, "android/app/src/main/java/com/conduit/companion/MakersSaver.kt")
READY = [os.path.join(ROOT, p) for p in ("macos/Conduit/Helpers/PhoneReady.swift", "linux/crates/conduit-scrcpy/src/shell/phone_ready.rs")]


def read(path):
    with open(path, encoding="utf-8") as f:
        return f.read().split("#[cfg(test)]")[0]


def sentences(source):
    """What the user reads: every text with a full stop at its end."""
    joined = re.sub(r"\\\n\s*", "", source)
    return {t for t in re.findall(r'"([^"\n]+)"', joined) if t.endswith(".")}


def pairs(source, pattern, normal):
    return {(key, normal(maker)) for keys, maker in re.findall(pattern, source) for key in re.findall(r'0x\w+|"\w+"', keys)}


class PhoneMakers(unittest.TestCase):
    def test_both_apps_say_the_same(self):
        mac, linux = sentences(read(SWIFT)), sentences(read(RUST))
        self.assertGreater(len(mac), 25)
        self.assertEqual(mac, linux)

    def test_both_apps_know_the_same_makers(self):
        mac = pairs(read(SWIFT), r"case ([^:\n]+): self = \.(\w+)", str.lower)
        linux = pairs(read(RUST), r"\n +([^=\n]+) => Self::(\w+),", str.lower)
        self.assertGreater(len(mac), 40)
        self.assertEqual(mac, linux)

    def test_the_phone_names_the_same_battery_pages(self):
        ways = {t for t in sentences(read(PHONE)) if "›" in t}
        self.assertGreater(len(ways), 5)
        # Only Xiaomi's switch can be read over adb, so the computers have it among the permissions.
        xiaomi = {w for w in ways if "Autostart" in w}
        self.assertEqual(xiaomi, {"Settings › Apps › Manage apps › Conduit: switch on Autostart."})
        for ready in READY:
            self.assertIn("Settings › Apps › Manage apps › Conduit and switch on Autostart.", read(ready))
        body = read(SWIFT).split("var keepsOpen")[1].split("default:")[0]
        self.assertEqual(ways - xiaomi, sentences(body))


if __name__ == "__main__":
    unittest.main()
