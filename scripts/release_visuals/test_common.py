"""Contract tests for the portable GPUI comparison engine, never a live app or upload."""
import json
from pathlib import Path
import tempfile
import unittest

from PIL import Image

if __package__:
    from . import common
else:
    import common


class ComparisonTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.path = self.root / 'v0.10.0/example.json'
        self.path.parent.mkdir()
        self.scene = dict(before='v0.9.0', after='v0.10.0', crop=[10, 5, 110, 70],
                          title='Queue', caption='Read each queued message.',
                          entry='Review the entire queue.', published_at='2026-11-01T02:03:04Z',
                          alt_before='One row', alt_after='Three rows', internal='never-export')
        self.calls = []

    def capture(self, scene, side):
        self.assertEqual(scene, self.scene)
        self.calls.append(side)
        scene['internal'] = 'ignored mutation'
        im = Image.new('RGB', (140, 80), '#333333')
        im.info['comment'] = 'never-export'
        im.putpixel((0, 0), (len(self.calls), 0, 0))  # Irrelevant clock outside the crop.
        if side == 'after':
            im.paste('#330033', (25, 20, 35, 30))
            im.paste('#330033', (90, 56, 105, 64))
        return im, {'sha256': side[0] * 64, 'revision': side[0] * 40, 'log': 'never-export'}

    def run_scene(self, capture=None, check=False):
        self.path.write_text(json.dumps(self.scene))
        return common.render(self.path, self.root / 'out', 'desktop', capture or self.capture, check=check)

    def test_lossless_pair_and_source_evidence(self):
        folder = self.run_scene()
        self.assertEqual(self.calls, ['before', 'before', 'after', 'after'])
        self.assertEqual({p.name for p in folder.iterdir()}, {'before.webp', 'after.webp', 'comparison.json'})
        manifest = json.loads((folder / 'comparison.json').read_text())
        self.assertEqual(manifest['regions'], [[8, 9, 24, 22], [73, 45, 29, 20]])
        self.assertEqual(manifest['source']['scene_sha256'], common.sha256(self.path))
        self.assertEqual(manifest['source']['size'], [140, 80])
        self.assertEqual(manifest['published_at'], self.scene['published_at'])
        self.assertEqual(manifest['entry'], self.scene['entry'])
        for side in common.SIDES:
            image = folder / (side + '.webp')
            self.assertEqual(manifest['source'][side]['webp_sha256'], common.sha256(image))
            with Image.open(image) as result:
                self.assertEqual(result.size, (110, 70))
                expected, _ = self.capture(self.scene.copy(), side)
                self.assertEqual(result.tobytes(), expected.crop((10, 5, 120, 75)).tobytes())
        for file in folder.iterdir():
            self.assertNotIn(b'never-export', file.read_bytes())

    def test_focus_is_relative_to_crop_and_never_modifies_the_image(self):
        self.scene['focus'] = [0, 0, 40, 40]
        folder = self.run_scene()
        manifest = json.loads((folder / 'comparison.json').read_text())
        self.assertEqual(manifest['regions'], [[8, 9, 24, 22]])
        with Image.open(folder / 'after.webp') as im:
            self.assertEqual(im.getpixel((80, 52)), (51, 0, 51))
        self.scene['focus'] = [50, 40, 10, 10]
        with self.assertRaisesRegex(ValueError, 'No visible change'):
            self.run_scene()

    def test_unstable_or_unverifiable_captures_write_nothing(self):
        for failure in ('geometry', 'unstable', 'identity', 'same', 'private-revision'):
            def capture(scene, side):
                image, proof = self.capture(scene, side)
                if failure == 'geometry' and side == 'after':
                    image = image.crop((0, 0, 130, 80))
                if failure == 'unstable':
                    image.putpixel((11, 10), (len(self.calls), 0, 0))
                if failure == 'identity':
                    proof['sha256'] = str(len(self.calls)) * 64
                if failure == 'same':
                    proof['sha256'] = 'a' * 64
                if failure == 'private-revision':
                    proof['revision'] = '/home/demo'
                return image, proof
            self.calls.clear()
            with self.subTest(failure=failure), self.assertRaises(ValueError):
                self.run_scene(capture)
            self.assertFalse((self.root / 'out').exists())

    def test_check_does_not_repair_or_create_files(self):
        with self.assertRaisesRegex(ValueError, 'Out of date'):
            self.run_scene(check=True)
        self.assertFalse((self.root / 'out').exists())
        out = self.run_scene()
        self.assertEqual(self.run_scene(check=True), out)
        (out / 'after.webp').write_bytes(b'stale')
        with self.assertRaisesRegex(ValueError, 'Out of date'):
            self.run_scene(check=True)
        self.assertEqual((out / 'after.webp').read_bytes(), b'stale')

    def test_reject_wrong_product_private_text_and_invalid_geometry(self):
        for change in ({'published_at': 'Dec 10'}, {'before': 'v0.11.0'}, {'after': 'v0.11.0'}, {'before': 'build-123'},
                       {'before': 'v0.9.0-beta.1'}, {'title': 'user@example.org'},
                       {'caption': '/home/someone/project'}, {'focus': [100, 10, 12, 34]},
                       {'crop': [0, 1, True, 5]}, {'crop': [3, 4, 0, 45]}):
            self.path.write_text(json.dumps(self.scene | change))
            with self.subTest(change=change), self.assertRaises(ValueError):
                common.load(self.path, 'desktop')
        self.assertEqual(self.calls, [])

    def test_mobile_build_numbers_are_not_marketing_versions(self):
        self.path = self.root / 'build-100/example.json'
        self.path.parent.mkdir()
        self.scene.update(before='build-99', after='build-100')
        self.path.write_text(json.dumps(self.scene))
        self.assertEqual(common.load(self.path, 'mobile'), self.scene)
        with self.assertRaises(ValueError):
            common.load(self.path, 'desktop')
        folder = common.render(self.path, self.root / 'out', 'mobile', self.capture)
        manifest = json.loads((folder / 'comparison.json').read_text())
        self.assertEqual(manifest['source']['renderer'], 'gpui-phone-preview-linux')
        self.assertEqual(manifest['product'], 'mobile')


if __name__ == '__main__':
    unittest.main()
