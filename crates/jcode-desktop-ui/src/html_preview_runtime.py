#!/usr/bin/env python3
"""Private WebKit renderer. JSON lines with binary BGRA payloads, no app RPC or shared profile.

Linux runtime: python-gobject, webkitgtk-6.0 + libxtst (or webkit2gtk-4.1 + python-cairo), xorg-server-xvfb.
This file is embedded in the Rust binary and launched with python3 -I.
"""
import html
import json
import os
import select
import signal
import subprocess
import sys
import tempfile
import time

MAX_SOURCE = 262144
# The enclosing policy cannot be relaxed by the generated document. The iframe
# has an opaque origin, no top navigation, popups, downloads, forms or same-origin.
CSP = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; frame-src about:; connect-src 'none'; media-src 'none'; object-src 'none'; worker-src 'none'; base-uri 'none'; form-action 'none'"
CHILD_CSP = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; frame-src 'none'; connect-src 'none'; media-src 'none'; object-src 'none'; worker-src 'none'; base-uri 'none'; form-action 'none'"


def css_literal(css):
    if not isinstance(css, str) or len(css.encode('utf-8')) > 32768:
        raise ValueError('Expected up to 32 KiB of CSS')
    return json.dumps(css).replace('<', r'\u003c')


def envelope(source, css='', assets='', themed=False):
    if not isinstance(assets, str) or len(assets.encode('utf-8')) > 96 * 1024:
        raise ValueError('Expected up to 96 KiB of bundled assets')
    if len(source.encode('utf-8')) > MAX_SOURCE:
        raise ValueError('HTML preview exceeds 256 KiB')
    child = '<!doctype html><meta http-equiv="Content-Security-Policy" content="' + CHILD_CSP + '">'
    # Set text, never parse CSS as markup. Move the sheet last after parsing
    # so unlayered overrides win ties with rules in the document head.
    child += ('''<style></style><script>(()=>{
        const sheet = document.currentScript.previousElementSibling;
        const assets = document.createElement('style');
        assets.textContent = ''' + json.dumps(assets).replace('<', r'\u003c') + ''';
        function apply(css, themed) {
            if (themed && !assets.isConnected) sheet.before(assets);
            if (!themed) assets.remove();
            sheet.textContent = css;
        }
        apply(''' + css_literal(css) + ',' + json.dumps(themed is True) + ''');
        addEventListener('DOMContentLoaded', () => document.documentElement.append(sheet));
        addEventListener('message', event => {
            if (event.source === parent && typeof event.data?.previewCSS === 'string') {
                event.stopImmediatePropagation();
                apply(event.data.previewCSS, event.data.themed);
            }
        }, true);
    })()</script>''' + source)
    return ('<!doctype html><meta http-equiv="Content-Security-Policy" content="' + CSP + '">'
            '<style>html,body{margin:0;width:100%;height:100%;overflow:hidden;background:white}'
            'iframe{border:0;display:block;width:100%;height:100%}</style>'
            '<iframe sandbox="allow-scripts" referrerpolicy="no-referrer" srcdoc="' + html.escape(child, quote=True) + '"></iframe>')


def emit(value):
    sys.stdout.write(json.dumps(value, separators=(',', ':')) + '\n')
    sys.stdout.flush()


class PrivateInput:
    """GTK4 events are immutable. Deliver native events only to our private Xvfb."""
    def __init__(self, display, window):
        import ctypes as c
        x = c.CDLL('libX11.so.6')
        self.xt = c.CDLL('libXtst.so.6')
        x.XOpenDisplay.restype = c.c_void_p
        self.conn = c.c_void_p(x.XOpenDisplay(display.encode()))
        if not self.conn:
            raise RuntimeError('Private input display unavailable')
        self.x = x
        self.scale = window.get_scale_factor()
        self.remainder = {'dx': 0., 'dy': 0.}
        x.XSetInputFocus(self.conn, c.c_ulong(window.get_surface().get_xid()), 1, 0)
        x.XFlush(self.conn)

    def pointer(self, kind, value):
        x, y = (round(float(value[k]) * self.scale) for k in ('x', 'y'))
        self.xt.XTestFakeMotionEvent(self.conn, 0, x, y, 0)
        if kind in ('down', 'up'):
            self.xt.XTestFakeButtonEvent(self.conn, 1, kind == 'down', 0)
        elif kind == 'scroll':
            for axis, negative, positive in [('dx', 6, 7), ('dy', 4, 5)]:
                delta = self.remainder[axis] + float(value.get(axis, 0))
                self.remainder[axis] = delta - int(delta)
                button = negative if delta < 0 else positive
                for _ in range(min(64, abs(int(delta)))):
                    self.xt.XTestFakeButtonEvent(self.conn, button, True, 0)
                    self.xt.XTestFakeButtonEvent(self.conn, button, False, 0)
        self.x.XFlush(self.conn)

    def key(self, display, keyval, shift):
        found, keys = display.map_keyval(keyval)
        if not found:
            return
        key = keys[0]
        codes = [key.keycode]
        if shift or key.level == 1:
            codes.insert(0, self.x.XKeysymToKeycode(self.conn, 0xffe1))  # Shift_L
        for code in codes:
            self.xt.XTestFakeKeyEvent(self.conn, code, True, 0)
        for code in reversed(codes):
            self.xt.XTestFakeKeyEvent(self.conn, code, False, 0)
        self.x.XFlush(self.conn)

    def close(self):
        self.x.XCloseDisplay(self.conn)


def run(display):
    import gi
    try:
        gi.require_version('WebKit', '6.0')
    except ValueError:
        gi.require_version('WebKit2', '4.1')
        gtk4 = False
    else:
        gtk4 = True
    version = '4.0' if gtk4 else '3.0'
    gi.require_version('Gtk', version)
    gi.require_version('Gdk', version)
    from gi.repository import Gdk, GLib, Gtk
    loop = GLib.MainLoop()
    if gtk4:
        gi.require_version('GdkX11', '4.0')
        from gi.repository import GdkX11, WebKit
        # WebKitGTK 6 always sandboxes web processes. Ephemerality and
        # downloads moved from WebContext to NetworkSession.
        context = WebKit.WebContext.new()
        session = WebKit.NetworkSession.new_ephemeral()
        view = WebKit.WebView(web_context=context, network_session=session)
    else:
        from gi.repository import WebKit2 as WebKit
        context = WebKit.WebContext.new_ephemeral()
        context.set_sandbox_enabled(True)
        if not context.get_sandbox_enabled():
            raise RuntimeError('WebKit process sandbox is unavailable')
        session = context
        view = WebKit.WebView(web_context=context)
    session.connect('download-started', lambda _, download: download.cancel())
    settings = view.get_settings()
    settings.set_hardware_acceleration_policy(WebKit.HardwareAccelerationPolicy.NEVER)
    settings.set_allow_file_access_from_file_urls(False)
    settings.set_allow_universal_access_from_file_urls(False)
    settings.set_javascript_can_access_clipboard(False)
    settings.set_javascript_can_open_windows_automatically(False)
    settings.set_enable_html5_database(False)
    settings.set_enable_html5_local_storage(False)
    settings.set_enable_developer_extras(False)
    settings.set_enable_media_stream(False)
    settings.set_enable_webrtc(False)
    settings.set_enable_webgl(False)
    settings.set_enable_dns_prefetching(False)
    settings.set_enable_hyperlink_auditing(False)
    view.connect('permission-request', lambda _, request: (request.deny(), True)[1])
    view.connect('context-menu', lambda *_: True)
    view.connect('create', lambda *_: None)
    view.connect('script-dialog', lambda _, dialog: True)
    # No generated document may navigate, including its own subframe. Only the
    # initial about:blank/srcdoc setup is allowed, not user-triggered navigation.
    def policy(_, decision, kind):
        if kind == WebKit.PolicyDecisionType.NAVIGATION_ACTION:
            action = decision.get_navigation_action()
            uri = action.get_request().get_uri()
            if uri not in ('about:blank', 'about:srcdoc'):
                decision.ignore()
                return True
        elif kind == WebKit.PolicyDecisionType.NEW_WINDOW_ACTION:
            decision.ignore()
            return True
        return False
    view.connect('decide-policy', policy)
    window = Gtk.Window(decorated=False) if gtk4 else Gtk.OffscreenWindow()
    window.set_default_size(800, 420)
    if gtk4:
        window.set_child(view)
        window.present()
        inputs = PrivateInput(display, window)
    else:
        window.add(view)
        window.show_all()
    view.grab_focus()
    state = {'ready': False, 'busy': False, 'timer': None, 'until': 0, 'css': None, 'last': None, 'busy_since': 0}
    context.connect('initialize-notification-permissions', lambda *_: None)

    def snapshot():
        if state['busy'] and time.monotonic() - state['busy_since'] > 10:
            emit({'type': 'error', 'message': 'Preview stopped responding. Pause or retry the document.'})
            loop.quit()
            return False
        if not state['ready'] or state['busy']:
            return True
        state['busy'] = True
        state['busy_since'] = time.monotonic()
        def done(widget, result):
            state['busy'] = False
            try:
                surface = widget.get_snapshot_finish(result)
                width, height = surface.get_width(), surface.get_height()
                stride = width * 4
                if not (0 < width <= 3200 and 0 < height <= 1800):
                    raise ValueError('Unexpected preview dimensions')
                if gtk4:
                    downloader = Gdk.TextureDownloader.new(surface)
                    downloader.set_format(Gdk.MemoryFormat.B8G8R8A8_PREMULTIPLIED)
                    pixels, pitch = downloader.download_bytes()
                    image = pixels.get_data()
                else:
                    surface.flush()
                    pitch = surface.get_stride()
                    image = bytes(surface.get_data())
                if pitch != stride:
                    image = b''.join(image[i:i+stride] for i in range(0, pitch*height, pitch))
                if len(image) != stride * height:
                    raise ValueError('Invalid preview payload')
                if (width, image) != state['last']:
                    state['last'] = (width, image)
                    emit({'type': 'frame', 'width': width, 'height': height})
                    data = memoryview(image)
                    while data:
                        data = data[os.write(1, data):]
                if time.monotonic() >= state['until']:
                    GLib.source_remove(state['timer'])
                    state['timer'] = None
            except Exception as error:
                GLib.source_remove(state['timer'])
                state['timer'] = None
                emit({'type': 'error', 'message': str(error)})
        view.get_snapshot(WebKit.SnapshotRegion.VISIBLE, WebKit.SnapshotOptions.NONE, None, done)
        return True

    def dirty():
        if state['ready'] and state['timer'] is None:
            state['timer'] = GLib.timeout_add(16, snapshot)
        # Short bursts capture DOM changes/transitions, then idle at zero paints.
        state['until'] = time.monotonic() + 1.0

    def apply_style():
        if state['ready'] and state['css'] is not None:
            script = ("document.querySelector('iframe').contentWindow.postMessage({previewCSS:"
                      + state['css'] + ',themed:' + json.dumps(state['themed']) + "}, '*');undefined")
            view.evaluate_javascript(script, -1, None, None, None, None)
            state['css'] = None

    def loaded(_, event):
        if event == WebKit.LoadEvent.FINISHED:
            state['ready'] = True
            apply_style()
            dirty()
    view.connect('load-changed', loaded)
    view.connect('web-process-terminated', lambda *_: (emit({'type': 'error', 'message': 'Preview browser stopped'}), loop.quit()))
    pointer_down = False
    focus_pending = False
    pending_keys = []

    def flush_keys():
        nonlocal focus_pending
        focus_pending = False
        for keyval, shift in pending_keys:
            inputs.key(Gdk.Display.get_default(), keyval, shift)
        pending_keys.clear()
        return False

    def command(value):
        nonlocal pointer_down, focus_pending
        kind = value.get('type')
        if kind == 'load':
            document = envelope(value['html'], value.get('css', ''),
                                value.get('assets', ''), value.get('themed'))
            state.update(ready=False, css=None, last=None)
            view.load_html(document, None)
        elif kind == 'style':
            state['css'] = css_literal(value['css'])
            state['themed'] = value.get('themed') is True
            apply_style()
        elif kind == 'resize':
            width = max(240, min(1600, int(value['width'])))
            height = max(180, min(900, int(value['height'])))
            window.set_default_size(width, height)
            window.set_size_request(width, height)
            view.set_size_request(width, height)
            if not gtk4:
                window.resize(width, height)
        elif gtk4 and kind in ('down', 'up', 'move', 'scroll'):
            inputs.pointer(kind, value)
            # Allow GTK and the web process to commit pointer focus before
            # dispatching keys received in the same batch as the click.
            if kind == 'up' and not focus_pending:
                focus_pending = True
                GLib.timeout_add(60, flush_keys)
        elif kind in ('down', 'up', 'move'):
            event_type = {'down': Gdk.EventType.BUTTON_PRESS, 'up': Gdk.EventType.BUTTON_RELEASE,
                          'move': Gdk.EventType.MOTION_NOTIFY}[kind]
            event = Gdk.Event.new(event_type)
            event.window = view.get_window()
            event.send_event = True
            event.time = Gdk.CURRENT_TIME
            event.x, event.y = float(value['x']), float(value['y'])
            event.x_root, event.y_root = event.x, event.y
            event.state = Gdk.ModifierType.BUTTON1_MASK if pointer_down else Gdk.ModifierType(0)
            if kind != 'move':
                event.button = 1
                pointer_down = kind == 'down'
            event.set_device(Gdk.Display.get_default().get_default_seat().get_pointer())
            view.event(event)
        elif kind == 'key':
            name = value.get('key', '')
            aliases = {'enter': 'Return', 'backspace': 'BackSpace', 'tab': 'Tab', 'escape': 'Escape',
                       'space': 'space', 'left': 'Left', 'right': 'Right', 'up': 'Up', 'down': 'Down',
                       'delete': 'Delete', 'home': 'Home', 'end': 'End'}
            keyval = Gdk.keyval_from_name(aliases.get(name.lower(), name))
            if not keyval and len(name) == 1:
                keyval = Gdk.unicode_to_keyval(ord(name))
            if gtk4:
                if focus_pending:
                    pending_keys.append((keyval, value.get('shift')))
                else:
                    inputs.key(Gdk.Display.get_default(), keyval, value.get('shift'))
                dirty()
                return
            for event_type in (Gdk.EventType.KEY_PRESS, Gdk.EventType.KEY_RELEASE):
                event = Gdk.Event.new(event_type)
                event.window = view.get_window()
                event.send_event = True
                event.time = Gdk.CURRENT_TIME
                event.keyval = keyval
                event.state = Gdk.ModifierType.SHIFT_MASK if value.get('shift') else Gdk.ModifierType(0)
                event.set_device(Gdk.Display.get_default().get_default_seat().get_keyboard())
                view.event(event)
        elif kind == 'scroll':
            event = Gdk.Event.new(Gdk.EventType.SCROLL)
            event.window = view.get_window()
            event.send_event = True
            event.time = Gdk.CURRENT_TIME
            event.x, event.y = float(value['x']), float(value['y'])
            event.direction = Gdk.ScrollDirection.SMOOTH
            event.delta_x, event.delta_y = float(value.get('dx', 0)), float(value.get('dy', 0))
            event.set_device(Gdk.Display.get_default().get_default_seat().get_pointer())
            view.event(event)
        elif kind == 'refresh':
            pass
        elif kind == 'quit':
            loop.quit()
        else:
            raise ValueError('Unknown preview command')
        dirty()

    # Binary reads avoid TextIO buffering swallowing queued JSON lines.
    pending = bytearray()
    def read_commands(fd, condition):
        if condition & GLib.IO_HUP:
            loop.quit()
            return False
        chunk = os.read(fd, 65536)
        if not chunk:
            loop.quit()
            return False
        pending.extend(chunk)
        if len(pending) > MAX_SOURCE * 8:
            raise ValueError('Preview command too large')
        while b'\n' in pending:
            line, _, rest = pending.partition(b'\n')
            pending[:] = rest
            try:
                command(json.loads(line))
            except Exception as error:
                emit({'type': 'error', 'message': str(error)})
        return True
    GLib.io_add_watch(sys.stdin.fileno(), GLib.IO_IN | GLib.IO_HUP, read_commands)
    GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, signal.SIGTERM, lambda: (loop.quit(), False)[1])
    emit({'type': 'ready', 'sandbox': True})
    loop.run()
    if gtk4:
        inputs.close()
    window.destroy()


def main():
    os.environ.pop('WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS', None)
    # Never attach GTK to the user's Wayland/X11 display or reuse their profile.
    with tempfile.TemporaryDirectory(prefix='jcode-html-') as root:
        for name in ('home', 'runtime', 'config', 'cache', 'data'):
            os.mkdir(os.path.join(root, name), 0o700)
        os.environ.update({'HOME': root + '/home', 'XDG_RUNTIME_DIR': root + '/runtime',
                           'XDG_CONFIG_HOME': root + '/config', 'XDG_CACHE_HOME': root + '/cache',
                           'XDG_DATA_HOME': root + '/data', 'GDK_BACKEND': 'x11', 'GDK_SCALE': '2',
                           'DBUS_SESSION_BUS_ADDRESS': 'unix:path=' + root + '/no-dbus',
                           'LIBGL_ALWAYS_SOFTWARE': '1', 'GSK_RENDERER': 'cairo'})
        read_fd, write_fd = os.pipe()
        server = subprocess.Popen(['/usr/bin/Xvfb', '-displayfd', str(write_fd), '-screen', '0',
                                   '3200x1800x24', '-nolisten', 'tcp'], pass_fds=(write_fd,),
                                  stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        os.close(write_fd)
        try:
            if not select.select([read_fd], [], [], 10)[0]:
                raise RuntimeError('Private preview display did not start')
            display = os.read(read_fd, 64).decode().strip()
            if not display.isdigit():
                raise RuntimeError('Private preview display unavailable')
            os.environ['DISPLAY'] = ':' + display
            run(':' + display)
        finally:
            os.close(read_fd)
            server.terminate()
            try:
                server.wait(timeout=3)
            except subprocess.TimeoutExpired:
                server.kill()
                server.wait()


if __name__ == '__main__':
    try:
        main()
    except Exception as error:
        emit({'type': 'error', 'message': 'HTML runtime unavailable: ' + str(error)})
        sys.exit(1)
