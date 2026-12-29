"""Native numbered workspace, minimap and ink checks on screenshot.py's Xvfb."""
import json
import math
import time

from default_directory_acceptance import NativeUI


def tab_centers(state):
    left = state["viewport"][0] - state["canvas_width"]
    return {slot: round(left + x) for slot, x in state["tab_targets"]}


def badge_center(width, row):
    # The minimap's left-hand number is separate from its panel track.
    return width - 131, round(23 + row * 22.25)


def measure(image, targets):
    """Read selection independently from the marks, underline and minimap."""
    assert sorted(targets, key=targets.get) == list(range(4)), "wrong workspace order"
    background = image.getpixel((targets[0] - 40, 20))

    def ink(x, y):
        return math.dist(image.getpixel((x, y)), background) > 15

    widths, underlines, numbers, fills = [], [], [], []
    for row in range(4):
        x = targets[row]
        assert all(ink(x, y) for y in range(11, 29)), ("missing ink mark", row)
        widths.append(sum(ink(i, 20) for i in range(x - 5, x + 6)))
        if all(ink(x, y) for y in (34, 35)):
            underlines.append(row)
        # One number beside each group. The live click check below also
        # verifies that each visible number activates the corresponding row.
        pixels = sum(ink(i, y) for i in range(x - 30, x - 8) for y in range(10, 30))
        assert pixels >= 6, ("missing workspace number", row)
        numbers.append(pixels)
        bx, by = badge_center(image.width, row)
        paper = image.getpixel((bx + 11, by))
        fill = sum(math.dist(image.getpixel((i, j)), paper) > 25
                   for i in range(bx - 7, bx + 7) for j in range(by - 6, by + 6))
        fills.append(fill / (14 * 12))
    badges = [row for row, fill in enumerate(fills) if fill > .6]
    assert len(badges) == 1, ("selected workspace is visually ambiguous", fills)
    assert underlines == badges, ("underline does not match minimap", underlines, badges)
    assert all(abs(w - (6 if i in badges else 3)) <= 1 for i, w in enumerate(widths)), widths
    return {"number_pixels": numbers, "mark_widths": widths, "badge_fill": fills,
            "visually_selected_workspace": badges[0]}


def verify(output, env, root, *, theme):
    state = root / "state"
    evidence = [output.with_name(f"{output.stem}-selected-{row + 1}.png") for row in range(4)]
    report = output.with_suffix(".workspace-identity.json")
    if any(path.exists() for path in [*evidence, report]):
        raise FileExistsError("workspace evidence already exists; choose a new output name")
    ui = NativeUI(output, env, root)

    def nav():
        return json.loads(next(line.partition("=")[2] for line in state.read_text().splitlines()
                               if line.startswith("navigation=")))

    def native(*args):
        ui.native(*args)
        time.sleep(.4)

    for slot in (1, 2, 3):
        native("mousemove", tab_centers(nav())[slot], 20, "click", 1)
        assert nav()["focused_slot"] == slot
        for _ in range(slot):
            native("key", "super+shift+j")
        assert nav()["active_row"] == slot
    assert [r["row"] for r in nav()["rows"] if r["panels"]] == [0, 1, 2, 3]
    if not nav()["sidebar_visible"]:
        native("key", "super+b")
    current = nav()
    assert current["sidebar_visible"]
    sections = round(current["viewport"][0] - current["canvas_width"] - 58)
    native("mousemove", sections, 20, "click", "--repeat", 5, 5)
    native("mousemove", 650, 500)
    assert "sidebar=Settings" in state.read_text()
    # The first Current window toggle is Workspace minimap. Check the
    # actual state transition, independently of the color scheme.
    assert not nav()["minimap_visible"]
    native("mousemove", 100, 128, "click", 1)
    native("mousemove", 650, 500)
    assert nav()["minimap_visible"]
    native("mousemove", sections, 20, "click", "--repeat", 5, 4)
    native("mousemove", 650, 500)
    assert "sidebar=Sessions" in state.read_text()
    results = []
    for row in range(4):
        other = (row + 1) % 4
        native("mousemove", tab_centers(nav())[other] - 16, 20, "click", 1)
        assert nav()["active_row"] == other and nav()["keyboard_panel"] == other
        native("mousemove", *badge_center(nav()["viewport"][0], row), "click", 1)
        ui.native("mousemove", 650, 500)
        image = ui.capture(f"selected-{row + 1}")
        current = nav()
        assert current["active_row"] == row and current["keyboard_panel"] == row, current
        metrics = measure(image, tab_centers(current))
        assert metrics["visually_selected_workspace"] == row, metrics
        metrics.update(requested_workspace=row, keyboard_panel=current["keyboard_panel"],
                       screenshot=evidence[row].name, number_clicked=other)
        results.append(metrics)
    report.write_text(json.dumps({"passed": True, "theme": theme, "frames": results}, indent=2) + "\n")
    print("Workspace identity PASS: four group numbers, minimap buttons, underlines and keyboard targets", flush=True)
