import contextlib
import io
import json
import tempfile
import unittest
from pathlib import Path

from PIL import Image

from ui_pixels import check, region


class Pixels(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.path = Path(directory.name)
        self.frame = Image.new("RGB", (6, 4))
        self.frame.save(self.path / "room.qt.png")

    def compare(self):
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            passed = check(self.path, [], dict([region("button=2,1,3,2")]))
        return passed, json.loads(output.getvalue())["regions"]

    def test_exact(self):
        self.frame.save(self.path / "room.iced.png")
        passed, regions = self.compare()
        self.assertTrue(passed)
        self.assertIsNone(regions["window"]["bounds"])
        self.assertEqual(regions["button"]["pixels"], 6)

    def test_one_channel_and_global_bounds(self):
        self.frame.putpixel((3, 1), (0, 0, 1))
        self.frame.putpixel((4, 2), (2, 2, 2))
        self.frame.save(self.path / "room.iced.png")
        passed, regions = self.compare()
        self.assertFalse(passed)
        self.assertEqual(regions["button"], dict(pixels=6, changed=2, max_error=2, bounds=[3, 1, 5, 3]))

    def test_outside_region_is_still_a_failure(self):
        self.frame.putpixel((5, 3), (1, 0, 0))
        self.frame.save(self.path / "room.iced.png")
        passed, regions = self.compare()
        self.assertFalse(passed)
        self.assertEqual(regions["button"]["changed"], 0)

    def test_missing_pair_and_wrong_size(self):
        with self.assertRaises(ValueError):
            self.compare()
        self.frame.crop((0, 0, 3, 3)).save(self.path / "room.iced.png")
        with self.assertRaises(ValueError):
            self.compare()


if __name__ == "__main__":
    unittest.main()
