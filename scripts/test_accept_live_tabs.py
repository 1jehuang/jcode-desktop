"""Negative controls for the real-rendered workspace tab acceptance checks."""
import importlib.util
from pathlib import Path
import unittest

from PIL import Image, ImageDraw

spec = importlib.util.spec_from_file_location(
    "accept_live_tabs", Path(__file__).with_name("accept-live-tabs.py"))
accept = importlib.util.module_from_spec(spec)
spec.loader.exec_module(accept)


class GroupedTabMeasurementTests(unittest.TestCase):
    def fixture(self):
        image = Image.new("RGB", (1440, 1000), (30, 30, 30))
        draw = ImageDraw.Draw(image)
        targets = []
        for row, pair in enumerate(((600, 614), (672, 700), (750, 764))):
            for position, x in enumerate(pair):
                targets.append((row * 2 + position, x - accept.CANVAS_LEFT))
                width = 6 if row == 1 else 3
                left = x - width // 2
                draw.rounded_rectangle((left, 8, left + width - 1, 31), radius=2, fill=(135, 165, 190))
        draw.rectangle((665, 34, 678, 35), fill=(220, 220, 220))
        navigation = {"active_row": 1, "focused_slot": 2, "tab_targets": targets,
                      "rows": [{"row": row, "panels": [{"slot": row * 2}, {"slot": row * 2 + 1}]}
                               for row in range(3)]}
        return image, navigation

    def test_accepts_compact_neighbors_and_moving_underline(self):
        image, nav = self.fixture()
        metrics = accept.measure_grouped_tabs(image, nav)
        self.assertEqual(metrics["gaps"], [58, 50])
        self.assertEqual(metrics["focused_underline_px"], 2)

    def test_rejects_multiple_focus_lines(self):
        image, nav = self.fixture()
        ImageDraw.Draw(image).rectangle((693, 34, 706, 35), fill=(220, 220, 220))
        with self.assertRaisesRegex(AssertionError, "ambiguous focus"):
            accept.measure_grouped_tabs(image, nav)

    def test_rejects_missing_mark(self):
        image, nav = self.fixture()
        ImageDraw.Draw(image).rectangle((590, 8, 610, 31), fill=(30, 30, 30))
        with self.assertRaisesRegex(AssertionError, "wrong ink width"):
            accept.measure_grouped_tabs(image, nav)

    def test_rejects_workspaces_on_wrong_sides(self):
        image, nav = self.fixture()
        nav["rows"][0]["panels"], nav["rows"][2]["panels"] = (
            nav["rows"][2]["panels"], nav["rows"][0]["panels"])
        with self.assertRaisesRegex(AssertionError, "numerical order"):
            accept.measure_grouped_tabs(image, nav)

    def test_rejects_neighbor_dominating_active_workspace(self):
        image, nav = self.fixture()
        nav["active_row"] = 0
        with self.assertRaisesRegex(AssertionError, "wrong workspace pitch"):
            accept.measure_grouped_tabs(image, nav)


if __name__ == "__main__":
    unittest.main()
