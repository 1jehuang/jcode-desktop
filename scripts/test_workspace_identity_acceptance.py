"""Negative controls for the native ink and minimap pixel verifier."""
import tempfile
import unittest
from pathlib import Path

from PIL import Image, ImageDraw
from workspace_identity_acceptance import badge_center, measure, verify


class WorkspaceIdentityMeasurementTests(unittest.TestCase):
    def test_existing_evidence_is_not_overwritten(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            evidence = root / "review-selected-1.png"
            evidence.write_bytes(b"previous evidence")
            with self.assertRaises(FileExistsError):
                verify(root / "review.png", {}, root, theme="warm-neutral")
            self.assertEqual(evidence.read_bytes(), b"previous evidence")

    def setUp(self):
        self.paper = (48, 43, 39)
        self.ink = (190, 180, 170)
        self.image = Image.new("RGB", (1440, 1000), self.paper)
        self.draw = ImageDraw.Draw(self.image)
        self.targets = {row: 640 + row * 50 for row in range(4)}
        for row, x in self.targets.items():
            width = 6 if row == 3 else 3
            left = x - width // 2
            self.draw.text((x - 20, 13), str(row + 1), fill=self.ink)
            self.draw.rounded_rectangle((left, 8, left + width - 1, 31), radius=2, fill=self.ink)
        selected = self.targets[3]
        self.draw.rectangle((selected - 7, 34, selected + 6, 35), fill=self.ink)
        self.badge(3, self.ink)

    def badge(self, row, color):
        x, y = badge_center(self.image.width, row)
        self.draw.rectangle((x - 8, y - 8, x + 8, y + 8), fill=color)

    def test_recognizes_four_marks_and_one_selection(self):
        result = measure(self.image, self.targets)
        self.assertEqual(result["mark_widths"], [3, 3, 3, 6])
        self.assertEqual(result["visually_selected_workspace"], 3)

    def test_rejects_missing_number(self):
        x = self.targets[0]
        self.draw.rectangle((x - 30, 10, x - 8, 30), fill=self.paper)
        with self.assertRaisesRegex(AssertionError, "missing workspace number"):
            measure(self.image, self.targets)

    def test_rejects_two_selected_workspaces(self):
        self.badge(0, self.ink)
        with self.assertRaisesRegex(AssertionError, "visually ambiguous"):
            measure(self.image, self.targets)

    def test_rejects_no_selected_workspace(self):
        self.badge(3, self.paper)
        with self.assertRaisesRegex(AssertionError, "visually ambiguous"):
            measure(self.image, self.targets)

    def test_rejects_mismatched_underline(self):
        self.badge(3, self.paper)
        self.badge(0, self.ink)
        with self.assertRaisesRegex(AssertionError, "underline does not match"):
            measure(self.image, self.targets)


if __name__ == "__main__":
    unittest.main()
