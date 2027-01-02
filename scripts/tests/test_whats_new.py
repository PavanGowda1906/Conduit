"""The notes after an update are one file for both apps: the Mac must know every icon in it, too.

Linux has this in its own test (`fallback_name`). On the Mac an unknown name is drawn as an empty circle.
"""

import json
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


class WhatsNew(unittest.TestCase):
    def test_the_mac_has_every_icon(self):
        notes = json.loads((ROOT / "linux/conduit-gtk/data/whatsnew.json").read_text(encoding="utf-8"))
        known = (ROOT / "macos/Conduit/UI/PixelTheme/PixelIcon.swift").read_text(encoding="utf-8")
        known = set(re.findall(r'"([a-z0-9_]+)":\s*"\\u\{', known))
        self.assertIn("check", known)
        for item in notes["items"]:
            if item.get("only") != "linux":
                self.assertIn(item["icon"], known, item["title"])


if __name__ == "__main__":
    unittest.main()
