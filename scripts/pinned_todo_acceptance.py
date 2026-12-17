"""Exercise the real pinned todo on screenshot.py's private Xvfb display."""
import subprocess
import time


def verify(output, env):
    from PIL import Image, ImageChops

    def capture(suffix):
        path = output.with_name(output.stem + suffix + ".png")
        subprocess.run(["import", "-window", "root", str(path)], env=env, check=True)
        return path

    def click():
        # Use the disclosure, not the selectable text in the intent line.
        subprocess.run(["xdotool", "mousemove", "1262", "87", "click", "1"],
                       env=env, check=True)
        time.sleep(2)

    collapsed = capture("-collapsed")
    click()
    expanded = capture("-expanded")
    # The default 1440x1000 fixture centers the 1120px paper. Its intent and
    # progress stay in place. Only the disclosure changes direction.
    header = (160, 46, 1250, 98)
    chevron = (1250, 78, 1274, 98)
    body = (170, 100, 1260, 152)
    with Image.open(collapsed) as before, Image.open(expanded) as after:
        assert ImageChops.difference(before.crop(header), after.crop(header)).getbbox() is None, \
            "expansion changed the compact todo header"
        assert ImageChops.difference(before.crop(chevron), after.crop(chevron)).getbbox(), \
            "the disclosure did not change direction"
        assert ImageChops.difference(before.crop(body), after.crop(body)).getbbox(), \
            "expansion did not reveal task details"
        assert before.getpixel((1180, 65)) == after.getpixel((1180, 180)), \
            "expanded details do not match the compact paper background"
    text = subprocess.check_output(["tesseract", str(expanded), "stdout"],
                                   env=env, stderr=subprocess.DEVNULL).decode()
    assert "Keep the pinned plan compact" in text, text
    assert "Inspect the real offline screenshot" in text, text
    click()
    restored = capture("-recollapsed")
    with Image.open(collapsed) as before, Image.open(restored) as after:
        card = (160, 46, 1280, 154)
        assert ImageChops.difference(before.crop(card), after.crop(card)).getbbox() is None
    print("Pinned todo: stable header, matching expanded paper, and native toggle verified")
