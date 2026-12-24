#!/usr/bin/env python3
"""Pixel/OCR acceptance for the exact six-node Mermaid desktop fixture.

Inputs are screenshot.py --transcript mermaid --mermaid-source
assets/previews/mermaid-tall.mmd outputs, neutral-light 1920x1080 and
neutral-dark 900x1080. Locate the chart by its painted node fills. Relative
crops deliberately verify actual on-screen text, not source strings or layout
metadata. --self-test rejects missing labels and a mismatched background.
"""
import argparse
from io import BytesIO
import json
from pathlib import Path
import subprocess

from PIL import Image, ImageDraw
from mermaid_preview_acceptance import diagram_pixels

# Both windows have room for the same natural fit. The transcript origin
# changes with the sidebar, window width, and available reading column.
NODES = [
    ("Start with an idea", (56, 3, 240, 33)),
    ("Make a plan", (91, 67, 206, 96)),
    ("Build it", (98, 132, 199, 160)),
    ("Does it work?", (88, 207, 209, 231)),
    ("Improve it", (8, 300, 131, 328)),
    ("Ship it", (176, 300, 280, 328)),
]
CAPTIONS = [
    ("Not yet", (-14, 263, 63, 278)),
    ("Yes", (252, 263, 293, 278)),
]


def verify(image, origin):
    left, top, right, _ = origin
    # These points are empty canvas and empty transcript at the same height.
    canvas = image.getpixel((left, top + 50))
    transcript = image.getpixel((right + 50, top + 50))
    assert canvas == transcript, ("canvas does not follow transcript palette", canvas, transcript)
    observed = {}
    for label, (x, y, end_x, end_y) in NODES + CAPTIONS:
        crop = image.crop((left + x, top + y, left + end_x, top + end_y))
        crop = crop.resize((crop.width * 4, crop.height * 4))
        buffer = BytesIO()
        crop.save(buffer, format="PNG")
        text = subprocess.run(
            ["tesseract", "stdin", "stdout", "--psm", "7"], input=buffer.getvalue(),
            check=True, capture_output=True, timeout=10,
        ).stdout.decode().strip()
        assert label.lower() == text.lower(), ("missing or clipped visible label", label, text)
        observed[label] = text
    return {"visible_nodes": len(NODES), "visible_captions": len(CAPTIONS),
            "labels": observed, "canvas_rgb": canvas, "transcript_rgb": transcript}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("light", type=Path)
    parser.add_argument("dark", type=Path)
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    results = {}
    for name, path, expected_size in (("light", args.light, (1920, 1080)),
                                      ("dark", args.dark, (900, 1080))):
        image = Image.open(path).convert("RGB")
        assert image.size == expected_size, (name, image.size, expected_size)
        bounds = diagram_pixels(image).bounds
        results[name] = verify(image, bounds)
        if args.self_test:
            left, top, right, bottom = bounds
            paper = results[name]["transcript_rgb"]
            clipped = image.copy()
            ImageDraw.Draw(clipped).rectangle((left, bottom - 40, right, bottom), fill=paper)
            missing = image.copy()
            ImageDraw.Draw(missing).rectangle((left - 18, top + 262, left + 65, top + 280), fill=paper)
            mismatched = image.copy()
            mismatched.putpixel((left, top + 50), (255, 0, 255))
            for label, invalid in (("clipped_bottom", clipped), ("missing_caption", missing),
                                   ("wrong_palette", mismatched)):
                try:
                    verify(invalid, bounds)
                except AssertionError:
                    results[name][f"rejects_{label}"] = True
                else:
                    raise AssertionError(f"oracle incorrectly accepted {name}/{label}")
    print(json.dumps(results, indent=2))


if __name__ == "__main__":
    main()
