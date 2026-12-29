"""Guard the canonical Jcode ink donut without requiring a sibling checkout."""
from pathlib import Path
import shutil
import struct
import subprocess
import unittest
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parents[1]
SVG = ROOT / "assets/icons/jcode.svg"
SMALL_SVG = ROOT / "assets/icons/jcode-small.svg"
PNG = ROOT / "assets/app-icon/icon-1024.png"
ICNS = ROOT / "assets/app-icon/Jcode.icns"
NS = {"svg": "http://www.w3.org/2000/svg"}


class BrandAssetsTests(unittest.TestCase):
    def test_svg_is_ink_trace_not_retired_halftone(self):
        root = ET.parse(SVG).getroot()
        self.assertEqual(root.attrib["viewBox"], "0 0 512.00 512.00")
        # The halftone dot screen is retired; the mark is traced pen-and-ink paths.
        self.assertEqual(root.findall(".//svg:circle", NS), [])
        self.assertGreater(len(root.findall(".//svg:path", NS)), 100)
        self.assertIn("pen and ink", root.find("svg:desc", NS).text)

    def test_small_svg_is_favicon_trace(self):
        root = ET.parse(SMALL_SVG).getroot()
        self.assertEqual(root.findall(".//svg:circle", NS), [])
        self.assertTrue(root.findall(".//svg:path", NS))

    def test_packaging_png_dimensions(self):
        data = PNG.read_bytes()
        self.assertEqual(data[:8], b"\x89PNG\r\n\x1a\n")
        self.assertEqual(struct.unpack(">II", data[16:24]), (1024, 1024))

    def test_macos_icns_is_present(self):
        data = ICNS.read_bytes()
        self.assertEqual(data[:4], b"icns")
        self.assertEqual(struct.unpack(">I", data[4:8])[0], len(data))

    @unittest.skipUnless(shutil.which("rsvg-convert"), "rsvg-convert is not installed")
    def test_packaging_png_is_rendered_from_current_svg(self):
        generated = subprocess.check_output([
            "rsvg-convert", "-w", "1024", "-h", "1024", "-b", "none", str(SVG)
        ])
        self.assertEqual(generated, PNG.read_bytes())


if __name__ == "__main__":
    unittest.main()
