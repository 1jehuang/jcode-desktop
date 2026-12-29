"""Native tab navigation checks on screenshot.py's private Xvfb display."""
import json
import subprocess
import time


def verify(output, env, root):
    state_file = root / "state"

    def state():
        try:
            return json.loads(next(line.partition("=")[2]
                                   for line in state_file.read_text().splitlines()
                                   if line.startswith("navigation=")))
        except (FileNotFoundError, StopIteration, json.JSONDecodeError):
            return None

    def native(*args):
        subprocess.run(["xdotool", *args], env=env, cwd=root, check=True, timeout=10)

    def settled(slot=None, row=None):
        deadline = time.monotonic() + 5
        while time.monotonic() < deadline:
            current = state()
            if (current and not current["camera_motion"] and not current["tab_motion"]
                    and (row is None or current["active_row"] == row)
                    and (slot is None or current["focused_slot"] == slot)):
                return current
            time.sleep(.01)
        raise AssertionError(("navigation did not settle", slot, state()))

    def click(slot):
        current = settled()
        x = current["viewport"][0] - current["canvas_width"] + dict(current["tab_targets"])[slot]
        native("mousemove", str(round(x)), "20", "mousedown", "1")
        native("mouseup", "1")
        return settled(slot)

    # Make a real 2D map with an overflowing lower row, through native keys.
    for slot, row in [(0, 0), (1, 1), (2, 2), (3, 2)]:
        click(slot)
        for destination in range(1, row + 1):
            native("key", "super+shift+j")
            settled(slot, destination)
        native("key", "super+f")
        time.sleep(.2)
        settled(slot, row)
    # Panels 2 and 3 passed through row 1 while moving down. Re-establish
    # its remembered panel and camera before measuring vertical trips.
    click(1)
    click(0)
    results = []
    # Enter row 2 at its remembered rightmost panel, then explicitly move
    # left within it. A click on a different, clipped panel must scroll X.
    for slot in [3, 1, 0, 3, 2, 0]:
        before = settled()
        x = before["viewport"][0] - before["canvas_width"] + dict(before["tab_targets"])[slot]
        native("mousemove", str(round(x)), "20", "mousedown", "1", "mouseup", "1")
        samples = []
        frame = None
        deadline = time.monotonic() + .35
        while time.monotonic() < deadline:
            current = state()
            if current and current["focused_slot"] == slot:
                if not samples or current["map_camera"] != samples[-1]["map_camera"]:
                    samples.append(current)
                if (current["row_motion"] and frame is None
                        and abs(current["map_camera"][1] - before["map_camera"][1]) > .4
                        and abs(current["map_camera"][1] - current["active_row"]) > .05):
                    path = output.with_name(f"{output.stem}-trip-{len(results)}.png")
                    frame = subprocess.Popen(["import", "-window", "root", "png:" + str(path)],
                                             env=env, cwd=root)
            time.sleep(.003)
        after = settled(slot)
        if frame is not None:
            assert frame.wait(timeout=10) == 0
        start, end = before["map_camera"], after["map_camera"]
        moving = [sample for sample in samples if sample["camera_motion"]]
        assert moving, ("tab click teleported without camera motion", slot, start, end)
        for axis in range(2):
            delta = end[axis] - start[axis]
            values = [start[axis]] + [s["map_camera"][axis] for s in samples] + [end[axis]]
            tolerance = .02 if axis else 1.0
            if abs(delta) <= tolerance:
                assert max(values) - min(values) <= tolerance, ("unexpected perpendicular motion", axis, values)
            else:
                direction = 1 if delta > 0 else -1
                assert all((b - a) * direction >= -tolerance for a, b in zip(values, values[1:])), (
                    "camera reversed or jumped away from its destination", axis, values)
        if abs(end[1] - start[1]) > .5:
            # Rows are stacked strips with their own scroll. A row change pans
            # straight up or down: the destination strip is already at its
            # own X, so it must not slide sideways during the vertical trip.
            xs = [s["rows"][s["active_row"]]["camera"] for s in moving]
            assert max(xs) - min(xs) <= 1.0, ("row change panned sideways", slot, xs)
        assert after["keyboard_panel"] == slot, "arrival lost composer focus"
        results.append({"slot": slot, "from": start, "to": end,
                        "samples": [{"camera": s["map_camera"], "moving": s["camera_motion"]}
                                    for s in samples]})
    output.with_suffix(".map-motion.json").write_text(json.dumps({"passed": True, "trips": results}, indent=2) + "\n")
    print(f"Map motion PASS: {len(results)} native tab trips, vertical row travel and correct focus", flush=True)
