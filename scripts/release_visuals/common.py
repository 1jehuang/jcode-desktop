"""Native comparison format v1. Keep this small, standalone module and its
contract tests identical in jcode-desktop and jcode-mobile. Neither release
pipeline should need a checkout or credentials for the other project.
"""
from __future__ import annotations

from datetime import datetime
import hashlib
import json
from pathlib import Path
import re
import tempfile


SIDES = ('before', 'after')
COPY = ('title', 'caption', 'alt_before', 'alt_after')
RENDERERS = {'desktop': 'gpui-linux', 'mobile': 'gpui-phone-preview-linux'}
PRIVATE = re.compile(r'/(?:home|Users|tmp|root|run/user|var/tmp)/|\.jcode/|[\w.+-]+@[\w.-]+\.[a-z]{2,}|'
                     r'\b(?:sk-|gh[pousr]_|github_pat_|Bearer )|\b[\w-]{40,}\b|[\x00-\x1f]', re.I)


def sha256(path: Path) -> str:
    with path.open('rb') as f:
        return hashlib.file_digest(f, 'sha256').hexdigest()


def _rect(rect, name, size=None):
    if not isinstance(rect, list) or len(rect) != 4 or any(type(x) is not int for x in rect):
        raise ValueError(f'{name} must be [x, y, width, height] in pixels')
    x, y, w, h = rect
    if min(x, y) < 0 or min(w, h) < 1 or (size and (x + w > size[0] or y + h > size[1])):
        raise ValueError(f'{name} outside image: {rect}')
    return (x, y, x + w, y + h)


def _parse(path, data, product):
    scene = json.loads(data)
    if not isinstance(scene, dict) or not re.fullmatch(r'[a-z0-9]+(?:-[a-z0-9]+)*', path.stem):
        raise ValueError(f'Invalid scene or slug: {path.name}')
    for field in COPY + (('entry',) if 'entry' in scene else ()):
        value = scene.get(field)
        if not isinstance(value, str) or not value.strip() or PRIVATE.search(value):
            raise ValueError(f'Invalid or private public text: {field}')
    published = scene.get('published_at')
    if published is not None:
        if not isinstance(published, str) or not re.fullmatch(r'[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z', published):
            raise ValueError('Expected a UTC publication date: YYYY-MM-DDTHH:MM:SSZ')
        datetime.strptime(published, '%Y-%m-%dT%H:%M:%SZ')
    if product not in RENDERERS:
        raise ValueError('Expected desktop or mobile')
    versions = [scene.get(key) for key in SIDES]
    pattern = r'v[0-9]+\.[0-9]+\.[0-9]+' if product == 'desktop' else r'build-[0-9]+|rev-[0-9a-f]{12}'
    if not all(isinstance(v, str) and re.fullmatch(pattern, v) for v in versions):
        raise ValueError(f'Invalid {product} comparison identifiers')
    before, after = versions
    if before == after or (product == 'mobile' and before.split('-')[0] != after.split('-')[0]):
        raise ValueError('Expected two distinct versions of the same kind')
    if not before.startswith('rev-'):
        a, b = (tuple(map(int, re.findall(r'[0-9]+', v))) for v in versions)
        if a >= b:
            raise ValueError('Expected an older version on the left')
    if path.parent.name != after:
        raise ValueError('The scene directory must match the after version')
    _rect(scene.get('crop'), 'crop')
    if 'focus' in scene:
        _rect(scene['focus'], 'focus', scene['crop'][2:])
    return scene


def load(path: Path, product: str) -> dict:
    """Offline validation, including on release runners without Pillow."""
    return _parse(path, path.read_bytes(), product)


def _evidence(proof, version, size):
    # Never forward unreviewed environment, path or log data into public JSON.
    result = {'sha256': proof.get('sha256')}
    if 'archive_sha256' in proof:
        result['archive_sha256'] = proof['archive_sha256']
    if not all(isinstance(v, str) and re.fullmatch('[0-9a-f]{64}', v) for v in result.values()):
        raise ValueError('Expected SHA-256 of the captured executable and any archive')
    if tuple(proof.get('size', size)) != size:
        raise ValueError('Capture evidence has different dimensions')
    for key in ('revision', 'jcode_revision', 'gpui_revision'):
        if key in proof:
            rev = proof[key]
            if not (isinstance(rev, str) and re.fullmatch('[0-9a-f]{40}', rev)):
                if key != 'revision' or not version.startswith('v') or rev != 'desktop-' + version:
                    raise ValueError(f'Invalid {key} in capture evidence')
            result[key] = rev
    if version.startswith('rev-') and not result.get('revision', '').startswith(version[4:]):
        raise ValueError('Preview revision does not match the scene')
    return result


def _bands(projection, gap):
    """Runs of ink separated by whitespace, in pixel coordinates."""
    start = last = None
    for i, ink in enumerate(projection):
        if ink:
            if start is not None and i - last > gap:
                yield start, last + 1
                start = None
            if start is None:
                start = i
            last = i
    if start is not None:
        yield start, last + 1


def _regions(a, b, focus):
    from PIL import ImageChops

    # Include changes in contrast and color, not just shape or luminance.
    r, g, blue = ImageChops.difference(a, b).split()
    mask = ImageChops.lighter(ImageChops.lighter(r, g), blue).point(lambda v: 255 if v >= 18 else 0)
    x, y, right, bottom = _rect(focus, 'focus', a.size)
    mask = mask.crop((x, y, right, bottom))
    result = []
    for top, end in _bands(mask.getprojection()[1], 16):
        band = mask.crop((0, top, mask.width, end))
        for left, stop in _bands(band.getprojection()[0], 32):
            part = band.crop((left, 0, stop, band.height))
            if part.histogram()[255] < 8:
                continue
            _, first, _, last = part.getbbox()
            x1, y1 = max(1, x + left - 7), max(1, y + top + first - 6)
            x2, y2 = min(a.width - 1, x + stop + 7), min(a.height - 1, y + top + last + 6)
            if x2 > x1 and y2 > y1:
                result.append([x1, y1, x2 - x1, y2 - y1])
    if not result:
        raise ValueError('No visible change in the selected area')
    if len(result) > 8:
        raise ValueError('Too many unrelated differences. Narrow the crop or focus.')
    return result


def render(path: Path, output: Path, product: str, capture, *, check=False) -> Path:
    """capture(scene, side) must independently launch a fresh, verified app."""
    from PIL import Image, ImageChops

    raw = path.read_bytes()
    scene = _parse(path, raw, product)
    dest = output / scene['after'] / path.stem
    source = {'renderer': RENDERERS[product], 'scene_sha256': hashlib.sha256(raw).hexdigest(),
              'crop': scene['crop']}
    if 'focus' in scene:
        source['focus'] = scene['focus']
    images = []
    for side in SIDES:
        for attempt in range(2):
            frame, proof = capture(json.loads(raw), side)
            if frame.mode != 'RGB' or list(frame.size) != source.setdefault('size', list(frame.size)):
                raise ValueError('Expected equally sized RGB screens')
            evidence = _evidence(proof, scene[side], frame.size)
            crop = frame.crop(_rect(scene['crop'], 'crop', frame.size))
            if not attempt:
                # A fresh image drops screenshot comments, profiles and EXIF.
                images.append(Image.frombytes('RGB', crop.size, crop.tobytes()))
                source[side] = evidence
            elif evidence != source[side] or ImageChops.difference(images[-1], crop).getbbox():
                raise ValueError(f'Unstable {side} capture. Exclude clocks, live data and animations.')
    if source['before']['sha256'] == source['after']['sha256']:
        raise ValueError('Refusing to compare the same binary with itself')
    width, height = images[0].size
    regions = _regions(*images, scene.get('focus', [0, 0, width, height]))
    metadata = {key: scene[key] for key in (*SIDES, *COPY)}
    for field in ('entry', 'published_at'):
        if field in scene:
            metadata[field] = scene[field]
    metadata.update(product=product, width=width, height=height, regions=regions, source=source)
    if not check:
        dest.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=None if check else dest.parent) as tmp:
        stage = Path(tmp)
        for side, image in zip(SIDES, images):
            webp = stage / f'{side}.webp'
            image.save(webp, lossless=True, method=6)
            source[side]['webp_sha256'] = sha256(webp)
        (stage / 'comparison.json').write_text(json.dumps(metadata, ensure_ascii=False, indent=2) + '\n', encoding='utf-8')
        if not check:
            dest.mkdir(exist_ok=True)
        for name in ('before.webp', 'after.webp', 'comparison.json'):
            file = dest / name
            if check:
                if not file.is_file() or file.read_bytes() != (stage / name).read_bytes():
                    raise ValueError(f'Out of date: {file}')
            else:
                (stage / name).replace(file)
    return dest
