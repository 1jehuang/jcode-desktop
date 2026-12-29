"""Native hover-only tab actions and shortcut tooltips on screenshot.py's private display."""
import json
import shutil

from default_directory_acceptance import NativeUI
from model_picker_acceptance import phrase_bounds


def hover_actions(ui):
    def target():
        state = (ui.root / "state").read_text()
        nav = json.loads(next(line.removeprefix("navigation=") for line in state.splitlines()
                              if line.startswith("navigation=")))
        return round(nav["viewport"][0] - nav["canvas_width"] + nav["tab_targets"][0][1])

    # The single live mark has a separate 32px-high title/action popover.
    center = target()
    rename = (center - 23, 44, center - 3, 64)
    close = (center + 1, 44, center + 21, 64)

    def ink(image, bounds):
        x1, y1, x2, y2 = bounds
        return sum(max(pixel) > 110 for pixel in image.crop(
            (x1 + 3, y1 + 3, x2 - 3, y2 - 3)).getdata())

    def reveal():
        ui.native("mousemove", center, 20)
        return ui.capture("tab-actions-hover")

    ui.native("mousemove", 400, 400)
    hidden = ui.capture("tab-actions-hidden")
    assert ink(hidden, rename) == 0 and ink(hidden, close) == 0, "Actions must be hidden at rest"
    hovered = reveal()
    assert ink(hovered, rename) > 3, "Rename icon did not appear beside title"
    assert ink(hovered, close) > 3, "Close icon did not appear beside title"
    assert center == target(), "Hover shifted the mark"
    title = (center - 210, 43, center - 26, 66)
    phrase_bounds(ui.words(hovered, title, "tab-title", psm=7), "Review markdown")

    def tooltip(x, y, phrase, label):
        ui.native("mousemove", x, y)
        ui.wait_frame(label, lambda image: phrase_bounds(
            ui.words(image, (max(0, x - 300), y + 9, min(image.width, x + 330), y + 50), label, psm=11), phrase))

    tooltip(center - 13, 54, "Rename session (F2)", "tab-rename-shortcut")
    tooltip(center + 11, 54, "Close tab (Super+Q)", "tab-close-shortcut")
    tooltip(hidden.width - 54, 20, "New session (Super+N)", "tab-new-shortcut")
    ui.native("mousemove", 400, 400)
    hidden_again = ui.capture("tab-actions-hidden-again")
    assert ink(hidden_again, rename) == 0 and ink(hidden_again, close) == 0, "Actions stayed visible after leaving"
    reveal()
    return rename, close, center


def verify(output, env, root):
    ui = NativeUI(output, env, root)
    report = {"passed": False}
    try:
        rename, close, center = hover_actions(ui)
        ui.click(rename)
        ui.wait_frame("tab-actions-rename-dialog", lambda image: phrase_bounds(
            ui.words(image, (450, 300, 1000, 700), "tab-actions-dialog", psm=11), "Rename session"))
        ui.native("key", "Escape")
        ui.native("mousemove", center, 20)
        ui.capture("tab-actions-reopened")
        ui.click(close)
        ui.wait_frame("tab-actions-closed", lambda image: phrase_bounds(
            ui.words(image, (center + 10, 8, center + 158, 33), "tab-actions-empty", psm=7), "Empty workspace"))
        shutil.copyfile(ui.artifact("tab-actions-hover.png"), output)
        report.update(passed=True, checks=["hidden-at-rest", "icons-beside-title", "stable-mark",
            "rename-shortcut", "close-shortcut", "new-shortcut", "hidden-on-leave",
            "rename-click-opens", "close-click-closes-tab-not-window"])
    except Exception as error:
        report["error"] = str(error)
        raise
    finally:
        output.with_suffix(".tab-actions.json").write_text(json.dumps(report, indent=2) + "\n")
