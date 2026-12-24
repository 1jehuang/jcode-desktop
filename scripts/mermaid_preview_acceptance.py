"""Verify shared inline Mermaid gestures on screenshot.py's private X11.

No live desktop sockets or harness actions are used. Native vector pixels must
change on zoom/pan and restore on Fit, with the sidebar staying mounted.
"""
from dataclasses import dataclass
import subprocess
import time

from PIL import Image, ImageChops, ImageDraw


def color_mask(image, color):
    channels = image.convert("RGB").split()
    masks = [channel.point([255 if value == target else 0 for value in range(256)])
             for channel, target in zip(channels, color)]
    return ImageChops.multiply(ImageChops.multiply(masks[0], masks[1]), masks[2])


@dataclass
class Diagram:
    mask: Image.Image
    count: int
    bounds: tuple

    @property
    def point(self):
        left, top, right, bottom = self.bounds
        return (left + right) // 2, (top + bottom) // 2

    @property
    def height(self):
        return self.bounds[3] - self.bounds[1]


def diagram_pixels(image):
    """Find Form's actual node fills, excluding unrelated transcript chrome."""
    remaining = ImageChops.lighter(color_mask(image, (23, 40, 61)),
                                   color_mask(image, (237, 245, 255)))
    remaining.paste(0, (0, 0, image.width, 110))
    remaining.paste(0, (0, 0, 8, image.height))
    remaining.paste(0, (image.width - 8, 0, image.width, image.height))
    remaining.paste(0, (0, image.height - 110, image.width, image.height))
    mask = Image.new("L", image.size)
    while (bounds := remaining.getbbox()) is not None:
        left, top, right, bottom = bounds
        seed = next((x, top) for x in range(left, right) if remaining.getpixel((x, top)))
        previous = remaining.copy()
        ImageDraw.floodfill(remaining, seed, 0)
        component = ImageChops.subtract(previous, remaining)
        x, y, end_x, end_y = component.getbbox()
        if (8 <= end_x - x < image.width * .7 and 8 <= end_y - y < (end_x - x) * 8
                and component.histogram()[255] >= 64):
            mask = ImageChops.lighter(mask, component)
    if mask.histogram()[255] < 200:
        raise AssertionError("Mermaid fixture's diagram nodes did not paint")
    return Diagram(mask, mask.histogram()[255], mask.getbbox())


def restored(initial, actual):
    changed = ImageChops.difference(initial.mask, actual.mask).histogram()[255]
    return changed < initial.count * .03


def verify(output, env, root):
    def mouse(*args):
        subprocess.run(["xdotool", *map(str, args)],
                       env=env, cwd=root, check=True, timeout=10)

    def capture(suffix, predicate):
        path = output.with_name(output.stem + suffix + ".png")
        if path.exists():
            raise FileExistsError(f"Refusing to overwrite acceptance artifact {path}")
        deadline = time.monotonic() + 15
        detail = "no frame captured"
        while time.monotonic() < deadline:
            time.sleep(.2)
            subprocess.run(["import", "-window", "root", "png:" + str(path)],
                           env=env, cwd=root, check=True, timeout=10)
            with Image.open(path) as image:
                frame = image.convert("RGB")
            try:
                actual = diagram_pixels(frame)
                detail = f"pixels={actual.count}, bounds={actual.bounds}"
                if predicate(actual):
                    return frame, actual
            except AssertionError as error:
                detail = str(error)
        raise AssertionError(f"Mermaid inline {suffix} failed: {detail}; screenshot={path}")

    before, initial = capture("-settled", lambda _: True)
    # One native Ctrl-wheel step changes the same inline viewport as normal images.
    mouse("mousemove", *initial.point, "keydown", "ctrl", "click", "4", "keyup", "ctrl")
    _, zoomed = capture("-inline-zoomed", lambda actual: not restored(initial, actual)
                        and actual.height > initial.height * 1.05)
    mouse("mousemove", *initial.point, "mousedown", "1", "mousemove_relative", "--", "-15", "8", "mouseup", "1")
    _, panned = capture("-inline-drag-panned", lambda actual: not restored(zoomed, actual))
    # Both outside rectangles can be clipped. Compare translated ink in
    # their common interior instead of measuring a clipped viewport edge.
    left, top, right, bottom = initial.bounds
    core = (left + 24, top - 6, right - 24, bottom + 10)
    expected = ImageChops.offset(zoomed.mask, -15, 8).crop(core)
    actual = panned.mask.crop(core)
    mismatch = ImageChops.difference(expected, actual).histogram()[255]
    assert mismatch < expected.histogram()[255] * .08, (zoomed.bounds, panned.bounds, mismatch)
    mouse("mousemove", *initial.point, "click", "5")
    _, wheel_panned = capture("-inline-wheel-panned", lambda actual: not restored(panned, actual))
    # Zooming back down clamps to Fit and restores every diagram pixel.
    mouse("mousemove", *initial.point, "keydown", "ctrl", "click", "--repeat", "12", "--delay", "30", "5", "keyup", "ctrl")
    capture("-inline-fit", lambda actual: restored(initial, actual))
    # The default Idea → Build → Test → Ship fixture has a long plain
    # connection at the center. Inspect a node, then that exact wire.
    def select(at):
        # Parking on the left edge opens the sidebar and shifts the transcript.
        mouse("mousemove", *at, "click", "1", "mousemove", before.width // 2, before.height - 160)

    select((left + 12, initial.point[1]))
    node, _ = capture("-node-selected", lambda actual: actual.count < initial.count * .85)
    dark = color_mask(before.crop(initial.bounds), (23, 40, 61)).getbbox() is not None
    selected = (25, 62, 88) if dark else (212, 235, 255)
    assert color_mask(node.crop(initial.bounds), selected).histogram()[255] > 500, "missing selected fill"
    select(initial.point)
    edge, _ = capture("-wire-selected", lambda actual: actual.count > initial.count * .9)
    x, y = initial.point
    accent = (101, 202, 255) if dark else (7, 102, 203)
    wire = (x - 18, y - 3, x + 18, y + 3)
    assert color_mask(edge.crop(wire), accent).histogram()[255] >= 24, "wire did not highlight"
    select(initial.point)
    cleared, _ = capture("-wire-cleared", lambda actual: restored(initial, actual))
    assert cleared.crop(wire) == before.crop(wire), "second click did not clear the wire"
    # With nothing selected, blank paper toggles inline expansion.
    select((left + 10, top - 10))
    expanded_frame, expanded = capture("-inline-expanded", lambda actual: actual.height > initial.height * 1.05)
    sidebar = (0, 48, max(1, left - 24), before.height)
    changed = ImageChops.difference(before.crop(sidebar), expanded_frame.crop(sidebar)).convert("L")
    assert sum(changed.histogram()[21:]) < 250, "Diagram click opened a separate overlay"
    select((expanded.bounds[0] + 10, expanded.bounds[1] - 10))
    capture("-inline-collapsed", lambda actual: restored(initial, actual))
    print(f"Mermaid inline acceptance passed: native pixels {initial.count} -> {zoomed.count}, "
          f"drag bounds {zoomed.bounds} -> {panned.bounds}, wheel bounds={wheel_panned.bounds}; "
          "Ctrl-wheel zoom, two-axis drag pan, scroll pan, Fit restoration, node and route selection, inline expand/collapse, sidebar preserved. "
          "Pinch anchoring, draft focus and momentum routing are covered by the GPUI regression test.")
