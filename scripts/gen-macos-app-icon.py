#!/usr/bin/env python3
"""Build assets/app-icon/Jcode.icns from the canonical ink brand SVGs.

macOS app icons sit on a plate (Apple's 824/1024 grid), so the transparent
website mark is placed on a white paper plate with a soft shadow. Sizes of
64 px and below use the favicon trace (silhouette, one heavy outline and a
shadow tone) because hatching turns to mush at small sizes, the same rule the
website applies to its favicon.

Usage, from the desktop root (needs rsvg-convert and iconutil):

    python3 scripts/gen-macos-app-icon.py
"""
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
MARK = ROOT / "assets/icons/jcode.svg"
SMALL = ROOT / "assets/icons/jcode-small.svg"
OUT = ROOT / "assets/app-icon/Jcode.icns"

PLATE_ORIGIN, PLATE_SIZE, PLATE_RADIUS = 100, 824, 185


def plate_svg(mark_svg: Path, inset: float) -> str:
    src = mark_svg.read_text()
    match = re.search(r"<svg\b([^>]*)>(.*)</svg>", src, re.S)
    if not match:
        raise SystemExit(f"{mark_svg}: not an SVG")
    attrs, body = match.groups()
    view_box = re.search(r'viewBox="([^"]+)"', attrs).group(1)
    body = re.sub(r"<title.*?</title>|<desc.*?</desc>", "", body, flags=re.S)
    p0, ps, r = PLATE_ORIGIN, PLATE_SIZE, PLATE_RADIUS
    size = ps * (1 - 2 * inset)
    offset = p0 + ps * inset
    return f"""<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024">
<defs>
  <filter id="shadow" x="-20%" y="-20%" width="140%" height="140%">
    <feGaussianBlur in="SourceAlpha" stdDeviation="10"/>
    <feOffset dy="10"/>
    <feComponentTransfer><feFuncA type="linear" slope="0.30"/></feComponentTransfer>
    <feMerge><feMergeNode/><feMergeNode in="SourceGraphic"/></feMerge>
  </filter>
</defs>
<rect x="{p0}" y="{p0}" width="{ps}" height="{ps}" rx="{r}" fill="#fff" filter="url(#shadow)"/>
<rect x="{p0 + 0.5}" y="{p0 + 0.5}" width="{ps - 1}" height="{ps - 1}" rx="{r}" fill="none" stroke="#111" stroke-opacity="0.10" stroke-width="1"/>
<svg x="{offset:.2f}" y="{offset:.2f}" width="{size:.2f}" height="{size:.2f}" viewBox="{view_box}" preserveAspectRatio="xMidYMid meet">{body}</svg>
</svg>
"""


def main() -> None:
    for tool in ("rsvg-convert", "iconutil"):
        if not shutil.which(tool):
            raise SystemExit(f"{tool} is required")
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        large = tmp / "large.svg"
        small = tmp / "small.svg"
        large.write_text(plate_svg(MARK, 0.13))
        small.write_text(plate_svg(SMALL, 0.15))
        iconset = tmp / "Jcode.iconset"
        iconset.mkdir()
        for size in (16, 32, 128, 256, 512):
            for scale in (1, 2):
                px = size * scale
                suffix = "@2x" if scale == 2 else ""
                src = small if px <= 64 else large
                subprocess.check_call([
                    "rsvg-convert", "-w", str(px), "-h", str(px), "-b", "none",
                    str(src), "-o", str(iconset / f"icon_{size}x{size}{suffix}.png"),
                ])
        subprocess.check_call(["iconutil", "-c", "icns", str(iconset), "-o", str(OUT)])
    print(f"wrote {OUT.relative_to(ROOT)}")


if __name__ == "__main__":
    main()
