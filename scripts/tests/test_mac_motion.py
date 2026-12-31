"""Nothing on the Mac may draw itself anew for every frame: Core Animation moves what never stands still."""
import pathlib
import re
import unittest

APP = pathlib.Path(__file__).resolve().parents[2] / "macos/Conduit"
# Each of these makes SwiftUI lay out the whole window at every step: a small wave took 40 % of a core (HANDOFF 10.7zb).
PER_FRAME = re.compile(r"TimelineView\(\s*\.animation|\.repeatForever|\bphaseAnimator\(|\bkeyframeAnimator\(")


class MacMotion(unittest.TestCase):
    def test_no_view_is_drawn_anew_for_every_frame(self):
        files = list(APP.rglob("*.swift"))
        self.assertGreater(len(files), 100)
        found = [f"{f.name}:{n}" for f in files for n, line in enumerate(f.read_text().splitlines(), 1)
                 if PER_FRAME.search(line) and not line.lstrip().startswith("//")]
        self.assertEqual(found, [], "use a layer, as PixelLayerMotion.swift does")


if __name__ == "__main__":
    unittest.main()
