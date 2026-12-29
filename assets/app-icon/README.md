# Jcode app icon

The canonical desktop logo is `../icons/jcode.svg`: the website's pen-and-ink
donut (`jcode-website/public/brand/jcode-mark.svg`), traced from the native
`jcode-brand-render-engine` render at the logo pose. The halftone dot screen is
retired and must not come back as an alternate logo.
`../icons/jcode-small.svg` is the website favicon trace (silhouette, one heavy
outline, one shadow tone) for sizes where hatching cannot survive.

- `icon-1024.png` is a transparent raster of the mark, for the Linux, FreeBSD
  and Windows packaging scripts, which require PNG input.
- `Jcode.icns` is the macOS app icon: the mark on a white paper plate (Apple's
  824/1024 grid), with the small trace at 64 px and below. It is built by
  `scripts/gen-macos-app-icon.py` and copied as-is by `package-macos.sh`.

Provider logos and unrelated UI icons in `../icons/` are not Jcode variants.

To sync after regenerating the website's brand assets, from the desktop root:

```sh
cp ../jcode-website/public/brand/jcode-mark.svg assets/icons/jcode.svg
cp ../jcode-website/public/favicon.svg assets/icons/jcode-small.svg
cp ../jcode-website/public/brand/jcode-mark-1024.png assets/app-icon/icon-1024.png
python3 scripts/gen-macos-app-icon.py
python3 -m unittest discover -s tests -p test_brand_assets.py
```

To regenerate the packaging PNG directly from the desktop SVG:

```sh
rsvg-convert -w 1024 -h 1024 -b none assets/icons/jcode.svg -o assets/app-icon/icon-1024.png
```
