"""Print reviewable Linux pins from saved public GitHub release JSON and local archives."""
import argparse
from datetime import datetime
import json
import os
from pathlib import Path
import re
import shutil
import sys
import tarfile
import tempfile

if not __package__:
    sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from scripts.release_visuals import common


VISUALS = Path(__file__).resolve().parents[2] / 'changelog/visuals'
LOCK = VISUALS / 'linux-x86_64.json'
ORIGIN = 'https://github.com/1jehuang/jcode-desktop-releases/releases'
VERSION = re.compile(r'v(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}')
SHA256 = re.compile('[a-f0-9]{64}')


def validate(pins):
    if not isinstance(pins, dict) or not pins:
        raise ValueError('Expected a non-empty Desktop distribution lock')
    seen = set()
    for version, pin in pins.items():
        if not VERSION.fullmatch(version):
            raise ValueError(f'Not a stable Desktop version: {version}')
        if not isinstance(pin, dict) or set(pin) != {'published_at', 'archive_sha256', 'sha256'}:
            raise ValueError(f'Incomplete or unexpected distribution metadata for {version}')
        published = str(pin['published_at'])
        if datetime.strptime(published, '%Y-%m-%dT%H:%M:%SZ').isoformat() + 'Z' != published:
            raise ValueError(f'Invalid publication date for {version}')
        for key in ('archive_sha256', 'sha256'):
            digest = pin[key]
            if not isinstance(digest, str) or not SHA256.fullmatch(digest) or digest in seen:
                raise ValueError(f'Invalid or reused {key} for {version}')
            seen.add(digest)
    return pins


def load_pins(path=LOCK):
    return validate(json.loads(path.read_bytes()))


def package(version):
    return f'Jcode-{version[1:]}-linux-x86_64'


def url(version):
    return f'{ORIGIN}/download/desktop-{version}/{package(version)}.tar.gz'


def extract(archives, version, archive_sha256, work):
    """Verify archive, extracting just one ordinary file to a caller-owned temp dir."""
    archive = archives / f'{package(version)}.tar.gz'
    if not archive.is_file() or archive.is_symlink() or common.sha256(archive) != archive_sha256:
        raise ValueError(f'Missing or unverified archive: {archive.name}. Expected {url(version)}')
    member_name = f'{package(version)}/jcode-desktop'
    binary = work / f'jcode-desktop-{version}'
    with tarfile.open(archive, 'r|gz') as bundle:
        for member in bundle:
            if member.name != member_name:
                continue
            if not member.isfile() or not 0 < member.size <= 512 * 1024 * 1024 or binary.exists():
                raise ValueError(f'Invalid or duplicate executable: {member_name}')
            with bundle.extractfile(member) as source, binary.open('xb') as target:
                shutil.copyfileobj(source, target)
    if not binary.is_file():
        raise ValueError(f'Missing executable: {member_name}')
    return binary


def unpack(archives, version, pin, work):
    binary = extract(archives, version, pin['archive_sha256'], work)
    if common.sha256(binary) != pin['sha256']:
        raise ValueError(f'Unverified Desktop executable for {version}')
    binary.chmod(0o500)
    return binary


def public_pin(release, archives):
    """For review only. Never write the lock or run newly downloaded binaries."""
    if not isinstance(release, dict) or not isinstance(release.get('assets'), list):
        raise ValueError('Expected public GitHub release JSON with assets')
    tag = release.get('tag_name')
    version = str(tag).removeprefix('desktop-')
    if (tag != 'desktop-' + version or not VERSION.fullmatch(version)
            or release.get('html_url') != f'{ORIGIN}/tag/{tag}'
            or release.get('draft') is not False or release.get('prerelease') is not False):
        raise ValueError('Expected a public stable jcode-desktop-releases tag')
    assets = [a for a in release['assets'] if isinstance(a, dict) and a.get('name') == package(version) + '.tar.gz']
    if (len(assets) != 1 or assets[0].get('state') != 'uploaded'
            or assets[0].get('browser_download_url') != url(version)
            or not re.fullmatch('sha256:[a-f0-9]{64}', str(assets[0].get('digest')))):
        raise ValueError(f'Expected one published asset with a digest: {url(version)}')
    digest = assets[0]['digest'].removeprefix('sha256:')
    with tempfile.TemporaryDirectory(dir=os.environ.get('JCODE_SCRATCH_DIR')) as tmp:
        binary = extract(archives, version, digest, Path(tmp))
        return validate({version: {'published_at': release['published_at'],
                                   'archive_sha256': digest, 'sha256': common.sha256(binary)}})


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('release', type=Path, help='public distribution release JSON from GitHub')
    parser.add_argument('--archives', type=Path, required=True)
    args = parser.parse_args()
    try:
        print(json.dumps(public_pin(json.loads(args.release.read_bytes()), args.archives), indent=2))
    except (KeyError, OSError, ValueError, tarfile.TarError) as error:
        parser.error(str(error))
