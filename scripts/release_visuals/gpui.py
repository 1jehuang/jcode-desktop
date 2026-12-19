"""Capture the real, packaged GPUI app in a fresh, networkless X11 namespace."""
import io
import os
from pathlib import Path
import subprocess
import sys
import tempfile


DRIVER = Path(__file__).resolve().parents[1] / 'screenshot.py'
ENV = {'PATH': '/usr/bin:/bin', 'LANG': 'C.UTF-8', 'OMP_THREAD_LIMIT': '1'}

# Only trusted arguments to the existing offline test driver. In particular, no
# executable, input text, environment, or per-side switches from scene JSON.
FIXTURES = {
    'history': ('--transcript', 'empty', '--history', '--panel-titles', 'Review markdown'),
    'queue': ('--transcript', 'streaming', '--queue-preview'),
    'html': ('--transcript', 'html', '--wait-for-html', '--settle-seconds', '2'),
    # A late launch toast can still obscure the goal just after Escape.
    'pinned': ('--transcript', 'all', '--settle-seconds', '3'),
}


def preflight(scenes):
    # The older release can only use 4.1. Checking Gtk 4 or WebKit 6 alone
    # would let an unsupported runtime turn into a misleading "before" frame.
    if any(s['fixture'] == 'html' and s['before'] == 'v0.7.4' for s in scenes):
        probe = "import gi, cairo; gi.require_version('WebKit2', '4.1'); gi.require_version('Gtk', '3.0')"
        result = subprocess.run(['/usr/bin/python3', '-I', '-c', probe], env=ENV,
                                capture_output=True, stdin=subprocess.DEVNULL, timeout=10)
        if result.returncode:
            raise RuntimeError('Desktop v0.7.4 HTML needs WebKit2GTK 4.1, GTK 3, PyGObject and pycairo. '
                               'WebKitGTK 6 alone is insufficient. See docs/release-visuals.md.')


def command(root, binary, scene):
    # A real passwd entry is needed by Openbox. Never expose the host's account,
    # home, network, /tmp, Wayland/X11 sockets, /run, GPU or session bus.
    uid, gid = os.getuid(), os.getgid()
    (root / 'passwd').write_text(f'fixture:x:{uid}:{gid}:Fixture:/tmp:/bin/sh\n')
    (root / 'group').write_text(f'fixture:x:{gid}:\n')
    (root / 'out').mkdir()
    args = ['bwrap', '--unshare-all', '--new-session', '--die-with-parent',
            '--dev', '/dev', '--proc', '/proc', '--tmpfs', '/tmp', '--dir', '/tmp/.X11-unix',
            '--tmpfs', '/run', '--tmpfs', '/var', '--ro-bind', '/usr', '/usr',
            '--ro-bind', root / 'passwd', '/etc/passwd', '--ro-bind', root / 'group', '/etc/group']
    for path in ('/bin', '/lib', '/lib64'):
        if Path(path).is_symlink():
            args.extend(['--symlink', os.readlink(path), path])
        else:
            args.extend(['--ro-bind-try', path, path])
    # Mesa needs CPU topology. The nested WebKit sandbox expects the other
    # mountpoints to exist but doesn't need actual hardware access.
    for path in ('/etc/fonts', '/etc/ld.so.cache', '/etc/xdg/openbox',
                 '/sys/devices/system/cpu', '/sys/devices/system/node'):
        args.extend(['--ro-bind-try', path, path])
    for name in ('block', 'bus', 'class', 'dev', 'firmware', 'module'):
        args.extend(['--dir', f'/sys/{name}'])
    width, height = scene['size']
    return [*args, '--ro-bind', binary, '/app/jcode-desktop',
            '--ro-bind', DRIVER, '/scripts/screenshot.py', '--bind', root / 'out', '/out',
            '--setenv', 'HOME', '/tmp', '--setenv', 'JCODE_SCRATCH_DIR', '/tmp', '--chdir', '/tmp',
            '--', '/usr/bin/python3', '-I', '/scripts/screenshot.py', '--no-build',
            '--binary', '/app/jcode-desktop', '/out/screen.png', '--size', f'{width}x{height}',
            *FIXTURES[scene['fixture']]]


def check_content(frame, scene, side, root):
    # A stable error panel or a half-typed queue is not a successful capture.
    # OCR checks only the region we would ship and never goes in the receipt.
    anchors = {
        'history': ('show past sessions' if side == 'before' else 'history session', 'review markdown'),
        'queue': ('review the final changes', 'then run the tests', 'summarize the results'),
        'html': ('two voices', 'different type', 'choose 01'),
        'pinned': ('see current work', 'keep the pinned plan compact'),
    }
    x, y, width, height = scene['crop']
    data = io.BytesIO()
    frame.crop((x, y, x + width, y + height)).save(data, 'PNG')
    text = subprocess.check_output(['tesseract', 'stdin', 'stdout', '--psm', '6'],
                                   input=data.getvalue(), cwd=root, env=ENV, timeout=15).decode().casefold()
    if 'beta testing' in text or not all(anchor in text for anchor in anchors[scene['fixture']]):
        raise ValueError(f"{scene[side]}: missing {scene['fixture']} content in the crop. "
                         'Check the fixture, fonts, WebKitGTK and Tesseract English data.')


def capture(work, binary, scene, side, *, retry_startup=True):
    from PIL import Image

    with tempfile.TemporaryDirectory(dir=work) as tmp:
        root = Path(tmp)
        result = subprocess.run(command(root, binary, scene), cwd=root, env=ENV,
                                stdin=subprocess.DEVNULL, capture_output=True, timeout=95)
        if result.returncode:
            # Older packaged GPUI builds can stall before creating a fixture on
            # a cold Mesa start. Never retry a captured image or a pixel mismatch.
            if (retry_startup and b'RuntimeError: App failed to render:' in result.stderr
                    and not (root / 'out/screen.png').exists()):
                print(f"{scene[side]}: no frame at startup, trying a fresh display once", file=sys.stderr)
                return capture(work, binary, scene, side, retry_startup=False)
            raise RuntimeError(f"{scene[side]}: private Xvfb capture failed: "
                               + result.stderr.decode(errors='replace')[-1600:])
        if b'screenshot-fixture' not in result.stdout:
            raise ValueError('Desktop did not report the offline screenshot session')
        with Image.open(root / 'out/screen.png') as screenshot:
            if screenshot.format != 'PNG' or list(screenshot.size) != scene['size']:
                raise ValueError('Unexpected Xvfb frame format or size')
            frame = screenshot.convert('RGB')
        check_content(frame, scene, side, root)
        return frame
