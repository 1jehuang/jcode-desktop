# Inline HTML previews

On supported Linux clients, ask the model to show an interactive chart or demo.
The model can call `inline_html` directly, for example:

```json
{"title":"Counter","html":"<button onclick='this.textContent++'>0</button>"}
```

Desktop advertises `supports_inline_html` to the harness when the local renderer
dependencies are available, even for remotely hosted agents. Other clients default
to off. A mobile client should opt in only after it can isolate untrusted scripts
from the app, device files, network, and persistent browser data.

Accumulate input JSON by call ID, then render the decoded `html` only on successful
completion. Display `title` as plain text. On resume use the `inline_html` history
tool input with the success receipt `Interactive preview ready.` The document
survives session changes, but browser state does not.

Desktop also recognizes **completed** fenced `html-preview` blocks as opt-in
interactive artifacts. Ordinary `html` fences, unfenced HTML, incomplete streamed
fences, and reasoning remain text/code. No HTML is interpreted by the host app.

````markdown
```html-preview
<!doctype html>
<style>body { font: 18px Inter, sans-serif; padding: 20px }</style>
<p style="font-family: 'Liberation Serif', serif">A real font specimen.</p>
<button onclick="this.textContent = 'Clicked!'">Try it</button>
```
````

Use self-contained HTML/CSS and optional inline JavaScript. Installed system
fonts are available by family name. Images and additional fonts must be supplied
as data URLs. External URLs, local paths, fetch, workers, forms, downloads, and
popups are not supported. Choosing something inside a document does **not**
change app settings or send a message. The user can tell the agent their choice.

## Surface

- Right-click the preview to show or hide its controls. By default only the document appears.
- **CSS** opens the styling controls for this preview. **Desktop theme** follows
  the app's light or dark setting with black ink on white or its inverse.
  Fonts and drawn details are bundled for offline use. **Original** removes
  the preset and its assets but keeps your overrides. Type additional
  rules and choose **Apply CSS** to restyle the current document without
  resetting its controls. **Reset** clears overrides and restores the preset.
  Overrides are local to the mounted card, not saved to history or copied with
  the original source. Both modes allow up to 16 KiB of overrides.
- The preset uses a low-priority CSS layer, so explicit document styles win.
  Use `var(--jc-bg, white)`, `var(--jc-text, black)` and `var(--jc-accent, teal)`
  to follow the app theme with standalone fallbacks. Also available: `--jc-muted`,
  `--jc-surface`, `--jc-border`, `--jc-link`, `--jc-font`, `--jc-mono`.
- Plain tables get alternating rows. A labeled `<progress value="16" max="38">16</progress>`
  uses the website's drawn bars. Add `data-winner` for a darker cross-hatch.
  Refresh the three generated stylesheets from the website checkout with
  `node tools/preview-theme.mjs --write ../jcode-desktop`.
- Native message card with **Source**, **Copy**, **Expand/Collapse**, and
  **Pause/Retry** controls. Copy copies source, not browser-selected text.
- Browser-rendered pixels at 2x density, clipped and laid out by GPUI. A private
  offscreen WebKit view receives pointer, drag, basic keyboard, and scroll input.
- Click the preview to focus it and scroll its content. Escape leaves preview
  focus. App control/command shortcuts are not forwarded to generated content.
- No separate browser window is opened and GTK never joins GPUI's event loop.
- Rendering happens in short bursts after load and interaction, not continuously.
  This first implementation is for documents and controls, not video, games, or
  continuous animations. IME, native browser accessibility, browser text copying,
  and native popup widgets are not implemented.
- State lasts while the preview remains mounted. Pause retains the last frame.
  Retry, history remount, and app reload restart the document. HTML source remains
  part of the original transcript, so no SDK/protocol migration is needed.

## Isolation

The Rust host launches its embedded Python helper with `-I`, an allowlisted
environment, and piped JSON messages. No tokens, app sockets, user browser
profiles, or Wayland/X11 display sockets are inherited. The helper creates a
private Xvfb display, temporary HOME/XDG directories, and an ephemeral WebKit
context with the browser process sandbox enabled. There is no app RPC bridge.

Generated HTML is escaped into an opaque-origin `srcdoc` iframe with only
`allow-scripts`. Both the enclosing document and the generated document have
restrictive CSPs. The enclosing policy cannot be relaxed by generated markup.
Navigation policies reject external and file URLs. Permission requests,
downloads, popups, clipboard access, media capture, WebRTC, WebGL, local storage,
DNS prefetch, and hyperlink auditing are disabled or denied.

This is defense in depth against web content, not a claim that browser-engine
vulnerabilities are impossible. Keep WebKitGTK updated. There is no hostile-code
container with a hard per-preview memory quota yet.

Limits: 256 KiB UTF-8 source, three active previews, bounded command/frame queues,
1600×900 CSS viewport, 3200×1800 maximum binary BGRA frames, initial-render and hung-snapshot timeouts.
Only the newest pending frame is kept, so dragging doesn't build up a backlog.
Old decoded images are evicted. Unmount/pause stops the helper and its private
process group. Unsupported platforms or missing runtime dependencies show an
error card with source/copy still available. No sandbox-disabling fallback exists.

## Runtime

Currently Linux-only. Arch packages: `python-gobject`, `xorg-server-xvfb`, and
either `webkitgtk-6.0` with `libxtst` or `webkit2gtk-4.1` with `python-cairo`.
The runtime is embedded in the UI library,
so installation does not require finding a source checkout. macOS/Windows need
an equivalent isolated backend before interactive rendering is enabled there.

## Verification

```sh
justrust test -p jcode-desktop-ui --lib html
python3 scripts/test_html_preview.py
python3 scripts/screenshot.py target/html-preview.png --transcript html --html-interact
```

The Python suite drives the actual sandboxed WebKit helper, verifies visible
click/keyboard/slider/scroll/resize changes, checks attempted local/network access
against a loopback request counter, and tests envelope escaping/size limits.
The screenshot path renders the actual GPUI chat with the bundled
`assets/previews/font-pairings.html` artifact, on an isolated desktop, then drives
the native Copy, Choose, slider, keyboard, Reset, scrolling, Escape,
expand/collapse, paused-input, retry, and source controls. Clipboard checks use
only the private X11 display. The native interaction check additionally requires
`xdotool` and ImageMagick.

See [acceptance evidence](html-preview-acceptance.md) for the requirement-to-check
mapping, measured before/after results, delivered-artifact identity, and explicit
validation boundaries.
