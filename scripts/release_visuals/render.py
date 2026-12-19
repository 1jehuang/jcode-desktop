#!/usr/bin/env python3
"""Validate or render Desktop release scenes offline. No build, download or publication."""
import argparse
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[2]
if not __package__:
    sys.path.insert(0, str(ROOT))
from scripts import release_notes
from scripts.release_visuals import common, gpui, packages


def validate(path, pins, changelog):
    scene = common.load(path, 'desktop')
    known = {*common.SIDES, *common.COPY, 'published_at', 'entry', 'note', 'fixture', 'size', 'crop', 'focus'}
    if path.suffix != '.json' or set(scene) - known:
        raise ValueError(f'{path}: unexpected scene file or fields: {sorted(set(scene) - known)}')
    if not isinstance(scene.get('fixture'), str) or scene['fixture'] not in gpui.FIXTURES:
        raise ValueError(f'{path}: expected an approved offline Desktop fixture')
    size = scene.get('size')
    if (not isinstance(size, list) or len(size) != 2 or any(type(n) is not int for n in size)
            or not (640 <= size[0] <= 3840 and 480 <= size[1] <= 2160)):
        raise ValueError(f'{path}: invalid Xvfb size')
    x, y, width, height = scene['crop']
    if x + width > size[0] or y + height > size[1]:
        raise ValueError(f'{path}: crop outside Xvfb screen')
    before, after = scene['before'], scene['after']
    if before not in pins or after not in pins:
        raise ValueError(f'{path}: missing public Linux distribution pin')
    if not pins[before]['published_at'] < pins[after]['published_at'] == scene.get('published_at'):
        raise ValueError(f'{path}: publication dates do not match the public releases')
    # Use the same exact-version parser as the release command, never the git fallback.
    section = release_notes.changelog_section(changelog, after[1:])
    note = scene.get('entry', scene.get('note'))
    bullets = [item.replace('`', '') for _, items in section[1] for item in items] if section else []
    if (('entry' in scene) == ('note' in scene) or not isinstance(note, str) or not note.strip()
            or not any(b == note or (note.endswith(('.', '?', '!')) and b.startswith(note + ' '))
                       for b in bullets)):
        raise ValueError(f'{path}: expected an entry or note from the {after} CHANGELOG.md section')
    return scene


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument('--validate', action='store_true', help='check scenes and pinned metadata only (stdlib)')
    mode.add_argument('--list-archives', action='store_true', help='print required public SHA-256 and URL pairs')
    mode.add_argument('--check', action='store_true', help='rerender and verify existing files without replacing them')
    parser.add_argument('--archives', type=Path, help='local directory of public Linux x86_64 .tar.gz packages')
    parser.add_argument('--output', type=Path, help='review directory, outside of the release packages')
    parser.add_argument('scenes', type=Path, nargs='*', help='defaults to all changelog/visuals/*/*.json')
    args = parser.parse_args(argv)
    if args.validate or args.list_archives:
        if args.archives or args.output:
            parser.error('metadata-only modes need neither --archives nor --output')
    elif not args.archives or not args.output:
        parser.error('capturing requires --archives and --output, or use --validate')

    pins = packages.load_pins()
    changelog = (ROOT / 'CHANGELOG.md').read_text(encoding='utf-8')
    paths = args.scenes or sorted(packages.VISUALS.glob('*/*.json'))
    if not paths:
        parser.error('no Desktop release scenes')
    scenes = [validate(path, pins, changelog) for path in paths]
    if len({(p.parent.name, p.stem) for p in paths}) != len(paths):
        parser.error('duplicate Desktop release scene')
    versions = sorted({scene[side] for scene in scenes for side in common.SIDES})
    if args.validate:
        print(f'Validated {len(scenes)} Desktop scenes and {len(versions)} stable distributions')
        return
    if args.list_archives:
        for version in versions:
            print(pins[version]['archive_sha256'], packages.url(version))
        return

    gpui.preflight(scenes)
    with tempfile.TemporaryDirectory(prefix='desktop-visuals-', dir=os.environ.get('JCODE_SCRATCH_DIR')) as tmp:
        work = Path(tmp).resolve()
        binaries = {v: packages.unpack(args.archives, v, pins[v], work) for v in versions}

        def capture(scene, side):
            version = scene[side]
            digest = common.sha256(binaries[version])
            if digest != pins[version]['sha256']:
                raise ValueError(f'{version}: Desktop executable changed before capture')
            frame = gpui.capture(work, binaries[version], scene, side)
            return frame, {'sha256': digest, 'archive_sha256': pins[version]['archive_sha256'],
                           'revision': 'desktop-' + version, 'size': scene['size']}

        for path in paths:
            print(common.render(path, args.output, 'desktop', capture, check=args.check), flush=True)


if __name__ == '__main__':
    try:
        main()
    except (ImportError, OSError, RuntimeError, ValueError, tarfile.TarError, subprocess.SubprocessError) as error:
        sys.exit(f'Desktop visuals: {error}')
