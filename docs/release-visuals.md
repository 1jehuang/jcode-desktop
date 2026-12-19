# Desktop before and after

Compare **two public stable Linux packages** in the same offline GPUI scene.
Desktop owns the recipes and checksums. The website owns the reviewed images,
comparison viewer and permanent links. Nothing here signs, builds, tags,
uploads, announces or deploys a release. This is separate from the
[in-app theme screenshots](release-orchestration.md#theme-screenshots).

## Reproduce a pair

From this repository, with Python 3.11 or newer:

```sh
scene=changelog/visuals/v0.8.1/queued-prompts.json
python3 scripts/release_visuals/render.py --validate
python3 scripts/release_visuals/render.py --list-archives "$scene"
```

Those commands are offline and need only the standard library. Download the
listed archives separately from the public `1jehuang/jcode-desktop-releases`
URLs, without credentials. Keep their exact filenames in a trusted directory
outside the checkout. Do not extract or install the app. For example:

```sh
work=$(mktemp -d)
mkdir "$work/packages"
python3 scripts/release_visuals/render.py --list-archives "$scene" |
while read -r sha url; do
  file="$work/packages/${url##*/}"
  curl -q --fail --location --proto '=https' --proto-redir '=https' "$url" -o "$file" || exit 1
  printf '%s  %s\n' "$sha" "$file" | sha256sum --check || exit 1
done
```

Use an x86-64 Linux capture environment with unprivileged user namespaces,
Bubblewrap, Xvfb, Openbox, xdotool, ImageMagick `import`, Mesa lavapipe,
Tesseract English data, system fonts and Pillow with WebP support. For HTML,
provide the [WebKit runtime](html-previews.md#runtime) to `/usr/bin/python3`.
**v0.7.4 requires WebKit2GTK 4.1, GTK 3, PyGObject and pycairo**, even if
WebKitGTK 6 is present. The reviewed captures used both WebKit2GTK 4.1 and
WebKitGTK 6 (2.54.4), Mesa 26.3.1 and Pillow 13.0.0 on Arch. Keep fonts,
Mesa, Pillow/libwebp and browser dependencies consistent for byte checks.
Use a dedicated capture environment rather than changing a user's setup.

```sh
python3 scripts/release_visuals/render.py --archives "$work/packages" --output "$work/review" "$scene"
python3 scripts/release_visuals/render.py --archives "$work/packages" --output "$work/review" --check "$scene"
```

Omit the scene argument in both listing and rendering to run every recipe.
`--check` independently recaptures the app and compares all three files
byte-for-byte without touching the originals. It never repairs drift.

## Add a visible change

1. Choose a real change in `CHANGELOG.md` with one scene both packages can
   render. Plan the fixture before release, but wait for public stable
   acceptance before pinning the package. Use the previous *published* stable
   release, not simply the previous git tag. Skip comparisons for changes that
   have no honest visual difference.
2. Save anonymous public GitHub release JSON for the new tag, and obtain its
   `Jcode-X.Y.Z-linux-x86_64.tar.gz` from the matching distribution release:

   ```sh
   tag=desktop-v0.8.1
   curl -q --fail --proto '=https' "https://api.github.com/repos/1jehuang/jcode-desktop-releases/releases/tags/$tag" -o "$work/$tag.json"
   python3 scripts/release_visuals/packages.py --archives "$work/packages" "$work/$tag.json"
   ```

   Review the printed pin against the official tag, date and asset digest,
   then add it to `changelog/visuals/linux-x86_64.json`. Pin the older version
   too if needed. The tool verifies the archive against the public receipt,
   never executes it, and never writes the lock. Saved JSON is an input for
   review, not an independent proof of publication. Never replace a published
   pin to work around a mismatch.
3. Copy a recipe under `changelog/visuals/vX.Y.Z/<slug>.json` for the **after**
   version. Use a short lowercase hyphenated slug, `before` and `after` IDs
   like `v0.7.4`, and the exact after `published_at` in `YYYY-MM-DDTHH:MM:SSZ`.
   Write a specific title, caption and distinct `alt_before` / `alt_after`.
   Set `entry` to the exact public changelog bullet. If the site omits that
   bullet from its short summary, use `note` instead, as in `pinned-progress`.
   Either must match the full curated bullet or its opening sentence, without
   Markdown backticks. Only `entry` is forwarded for inline placement.
4. Choose one approved `fixture`: `history` opens synthetic sidebar history,
   `queue` really types three Ctrl+Enter prompts and leaves an unsent draft,
   `html` waits for the embedded browser's font sampler, and `pinned` shows
   task progress. For a new fixture, extend the driver, the argument allowlist
   and OCR checks in `scripts/release_visuals/gpui.py`. Never put commands,
   account data, environment variables or per-side overrides in scene JSON.
5. Set the common Xvfb `size` and `crop: [x, y, width, height]` in unscaled
   screen pixels. Optional `focus` has the same format **relative to the crop**
   and limits only the diff outline. Leave room for that outline. Avoid clocks,
   spinners, window versions and random prompts. Do not mask, resize or redraw.
6. Validate, render and replay. Inspect **both** WebPs at native size for
   readability, identical input and private data. Check that the site outline
   points to the change rather than unrelated text. Commit the recipes and
   verified pins here, never the binary archives, scratch files or website assets.

## Review and handoff

Each `$work/review/<after>/<slug>/` contains `before.webp`, `after.webp` and
`comparison.json`. After review, in a separate website checkout, run the
local importer with the matching Desktop checkout, for example:

```sh
python3 tools/changelog/import_native.py desktop "$work/review/v0.8.1/queued-prompts" \
  --app /path/to/jcode-desktop --reviewed
```

The permanent URL is `https://jcode.sh/releases#visual-desktop-<after>-<slug>`.
The website stores the three reviewed files under
`public/release-visuals/desktop/<after>/<slug>/`. Import is not publication.

## Verification boundaries

- The renderer requires the reviewed SHA-256 of both the distribution archive
  and the packaged `jcode-desktop`. Only the exact regular executable member
  is extracted. No running app, checkout binary or companion service is used.
- Each sample runs `scripts/screenshot.py --no-build` in a new networkless
  Bubblewrap namespace with private Xvfb, software rendering, synthetic account
  identity, ephemeral HOME/XDG and an allowlisted environment. A cold startup
  with no frame can retry once. OCR failure and unstable pixels never retry.
- The renderer verifies fixture content in each crop, requires two independent
  identical captures per side and a meaningful difference between sides, then
  records the scene, package, executable and lossless WebP hashes. Resolve any
  mismatch at the source. Do not weaken checks to meet a release deadline.
- The existing `python3 -m unittest discover -s tests -v` release suite, run by
  auto-release and public distribution CI, validates all recipes, curated notes
  and pins without downloads, a GUI, Pillow or publishing credentials. Missing
  visuals are not a release gate. Run `python3 -m unittest discover -s scripts/release_visuals -v`
  for additional image-contract tests with Pillow installed.
