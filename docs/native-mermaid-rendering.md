# Native Mermaid rendering

Desktop draws flowcharts directly in the Markdown column, with the same Form
engine as Jcode Mobile (iPhone and Android) and the TUI. It does not rasterize
the diagram or load a browser. See [Explore a Mermaid flowchart](desktop-guide.md#explore-a-mermaid-flowchart)
for the gestures and copy behavior.

## From a fence to an interactive chart

1. Markdown keeps an open `mermaid` or `mmd` fence as selectable code. The same
   source stays available for pending, rejected or oversized diagrams. The
   input limit is the shared `form_mermaid::MAX_INPUT` (16 KiB). Unsupported
   syntax or non-ASCII flowchart labels are not silently rewritten.
2. A visible paint requests layout after the frame. Measuring offscreen history
   never starts a renderer. A 16-entry cache shares pending work, successful
   geometry and rejections by exact source and renderer. One background job at
   a time bounds evaluator memory. The Form program and checked scene decoder
   come from the pinned Jcode checkout's `vendor/form-mermaid`. The host prints
   its bundled notice with `jcode-desktop --form-mermaid-license`.
3. `jcode-desktop-model/src/mermaid/flow.rs` adapts Mobile's layout. It keeps
   the original routes, tries several text widths and can transpose the graph
   if doing so significantly improves readability. The column, reader height
   and font size determine the fit, not the visible slice of a scrolling row.
   The plot uses at most 520 logical pixels of height at Fit.
4. GPUI paints paths, arrowheads and shapes in the current light or dark
   palette. Each visible node and connection is an accessible control. Hit
   testing uses the same zoomed, panned geometry as painting. It checks the
   actual line segments, not a return route's enclosing rectangle.
5. Each mounted occurrence owns its selection and camera. A changed layout
   resets the camera to Fit but keeps the selected Form ID. Repainting,
   appending text or showing the same graph in another panel does not change
   the selection. `InlineImage` shares the existing Desktop gesture and scroll
   policy, with up to 12× zoom for flowcharts and 4× for other media.

Other recognized families (such as sequence, state and pie diagrams) retain
Desktop's mmdr vector path. It normalizes SVG through usvg into scene commands,
including outlined text, and tessellates them for GPUI. These scenes are
cached per effective theme. They support inline gestures, not individual
flowchart targets. A rejected flowchart never goes through this second engine.

## Reproduce the checks

Use fresh artifact names. The offline harness starts the real Desktop binary
on a private Xvfb display. Build the paired host and UI plugin first.

```sh
justrust test --locked -p jcode-desktop-model mermaid
justrust test --locked -p jcode-desktop-ui --lib mermaid -- --test-threads=1
justrust build --locked -p jcode-desktop -p jcode-desktop-ui
python3 scripts/screenshot.py target/form-light.png --no-build --transcript mermaid \
  --mermaid-source assets/previews/mermaid-tall.mmd --theme neutral-light --size 1920x1080
python3 scripts/screenshot.py target/form-dark.png --no-build --transcript mermaid \
  --mermaid-source assets/previews/mermaid-tall.mmd --theme neutral-dark --size 900x1080
python3 scripts/accept-native-mermaid.py target/form-light.png target/form-dark.png --self-test
python3 scripts/screenshot.py target/form-input.png --no-build --transcript mermaid --mermaid-interact
python3 scripts/screenshot.py target/form-input-light.png --no-build --transcript mermaid \
  --mermaid-interact --theme neutral-light
python3 scripts/accept-mermaid.py --output-dir target/form-reload
```

The tall fixture checks six node labels and two branch captions with Tesseract
and compares the empty canvas with the surrounding transcript. The negative
controls erase the final nodes, remove a caption and change the canvas color.
The default horizontal fixture exercises selection, deselection, zoom, pan,
Fit and inline expansion. The reload test sends Ctrl+R twice, checks actual
plugin activations and compares the same diagram region after each swap.
It uses the prebuilt plugin rather than compiling inside the isolated display.
GPUI tests additionally cover streamed messages, read-only Markdown, keyboard
activation, clipboard contents, resizing, pinch events and composer focus.

## Original scene renderer results (2026-09-07)

These measurements predate the Form flowchart path and describe the earlier
mmdr fixtures and sizing policy.

- Pinned upstream scene API: `3726ccbffe0e8032361eb9668694b24f77858060`.
- `cargo test -p jcode-desktop-ui --lib mermaid -- --test-threads=1`:
  **18 passed**, including all 23 diagram families, three real streamed transcript
  sizing/resize tests, scene cache/theme checks, and media preview behavior.
- `cargo build -p jcode-desktop`: passed with the pinned Git dependency.
- Inspected `target/mermaid-native-light-final.png` (1920×1080) and
  `target/mermaid-native-dark-final.png` (900×1080): all six original nodes,
  branch labels, arrowheads, and feedback loop are visible with matching palettes.
- Upstream scene-only unit, integration, and doctests pass. Its broader existing
  suite has a separately reproduced layout-cycle fixture failure without scene
  enabled, so this change does not claim a clean upstream full-suite run.

### Quantitative acceptance follow-up

```sh
python3 scripts/accept-native-mermaid.py \
  target/mermaid-native-light-final.png target/mermaid-native-dark-final.png --self-test
cargo test -p jcode-desktop-ui --lib native_mermaid_integration_tests \
  -- --test-threads=1 --nocapture
```

The OCR/pixel oracle found **6/6 visible node labels in each real screenshot**,
including the previously clipped final nodes. Empty diagram canvas pixels exactly
match the surrounding transcript: light `(248,247,244)` and dark `(29,32,35)`.
All four negative controls were rejected: hiding the bottom nodes and substituting
a wrong canvas color, independently in both themes. This is fixture-specific
pixel acceptance, not a general-purpose screenshot recognizer.

The repeated production GPUI resize run passed all three tests and measured:

| Case | Natural diagram | Actual native canvas |
| --- | --- | --- |
| Original TD, narrow | 354.3×597.87 | 288×486 |
| Original TD, wide | 354.3×597.87 | 308×520 |
| Small TD, three window widths | 100.8×75 | 101×75 in all three |
| Wide LR, narrow then wide | 1036.4×75 | 288×21 then 623.5×45 |

Resizing back restores identical bounds. Every canvas is inside its response,
preserves aspect ratio within one layout pixel, and reserves exactly its rendered
height. Evidence artifacts are `target/native-mermaid-pixel-acceptance.json` and
`target/native-mermaid-sizing-evidence.log`. The remote rebuild request was
followed by activation of UI generation 7 in the running desktop log.
