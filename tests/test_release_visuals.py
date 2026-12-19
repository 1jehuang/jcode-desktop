"""Offline Desktop release preflight. No Pillow, app builds, credentials, or network."""
from hashlib import sha256
import io
import json
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest.mock import Mock, patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from scripts import screenshot
from scripts.release_visuals import common, gpui, packages, render


class DesktopSceneTests(unittest.TestCase):
    def test_every_scene_validates_offline_in_the_release_suite(self):
        files = set(packages.VISUALS.rglob('*.json')) - {packages.LOCK}
        self.assertTrue(files)
        self.assertEqual(files, set(packages.VISUALS.glob('*/*.json')))
        # Match auto-release.yml and publish-public-release.yml's stdlib-only environment.
        result = subprocess.run([sys.executable, '-I', '-S', str(Path(render.__file__)), '--validate'],
                                capture_output=True, text=True, check=True)
        self.assertIn(f'Validated {len(files)} Desktop scenes', result.stdout)

    def test_capture_settings_cannot_be_injected_or_decoupled_from_the_release(self):
        pins = packages.load_pins()
        changelog = (ROOT / 'CHANGELOG.md').read_text(encoding='utf-8')
        scene = common.load(packages.VISUALS / 'v0.8.1/queued-prompts.json', 'desktop')
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / 'v0.8.1/queue.json'
            path.parent.mkdir()
            for changes in ({'before': 'v0.7.4-beta.1'}, {'before': 'v0.7.2'}, {'after': 'v0.8.2'},
                            {'published_at': pins['v0.7.4']['published_at']}, {'entry': 'Queued prompts'},
                            {'entry': 'Fixed a memory leak in long-running windows.'}, {'note': 'Another.'},
                            {'size': [640, False]}, {'crop': [0, 10, 650, 200]}, {'fixture': 'production'},
                            {'args': ['--binary', 'local']}, {'env': {'DISPLAY': ':0'}}, {'after_crop': scene['crop']}):
                with self.subTest(changes=changes), self.assertRaises(ValueError):
                    path.write_text(json.dumps(scene | changes))
                    render.validate(path, pins, changelog)

    def test_metadata_modes_print_only_the_required_official_packages(self):
        with patch('sys.stdout', new_callable=io.StringIO) as out, patch.object(packages, 'unpack') as unpack:
            render.main(['--list-archives', str(packages.VISUALS / 'v0.8.1/queued-prompts.json')])
        unpack.assert_not_called()
        lines = out.getvalue().splitlines()
        self.assertEqual(len(lines), 2)
        self.assertIn('1jehuang/jcode-desktop-releases/releases/download/desktop-v0.7.4/', lines[0])
        self.assertTrue(lines[1].endswith('/desktop-v0.8.1/Jcode-0.8.1-linux-x86_64.tar.gz'))

    def test_missing_webkit_dependency_stops_before_any_capture(self):
        path = packages.VISUALS / 'v0.8.1/html-previews.json'
        with patch.object(gpui.subprocess, 'run', return_value=Mock(returncode=1)), \
                patch.object(packages, 'unpack') as unpack, self.assertRaisesRegex(RuntimeError, '4.1'):
            render.main(['--archives', 'unused', '--output', 'unused', str(path)])
        unpack.assert_not_called()

    def test_html_waits_for_painted_browser_not_just_the_window(self):
        app = Mock()
        app.poll.return_value = None
        responses = [b'frame', b'Loading', b'next', b'Two voices. Different type. Choose 01']
        with patch.object(screenshot.subprocess, 'check_output', side_effect=responses) as run, \
                patch.object(screenshot.time, 'sleep') as pause:
            screenshot.wait_for_html(app, {'DISPLAY': ':99'}, ROOT)
        pause.assert_called_once()
        self.assertEqual(run.call_args.kwargs['input'], b'next')
        app.poll.return_value = 1
        with self.assertRaisesRegex(RuntimeError, 'did not paint'):
            screenshot.wait_for_html(app, {}, ROOT)

    def test_final_ocr_rejects_toasts_and_an_incomplete_queue(self):
        scene = common.load(packages.VISUALS / 'v0.8.1/queued-prompts.json', 'desktop')
        complete = b'Review the final changes\nThen run the tests\nSummarize the results'
        frame = Mock()
        with patch.object(gpui.subprocess, 'check_output', return_value=complete) as ocr:
            gpui.check_content(frame, scene, 'after', ROOT)
            for text in (complete + b' in beta testing', b'Then run the tests'):
                ocr.return_value = text
                with self.assertRaisesRegex(ValueError, 'missing queue'):
                    gpui.check_content(frame, scene, 'after', ROOT)

    @unittest.skipUnless(sys.platform.startswith('linux'), 'Linux display adapter')
    def test_private_namespace_and_offline_driver_are_mandatory(self):
        scene = common.load(packages.VISUALS / 'v0.8.1/queued-prompts.json', 'desktop')
        with tempfile.TemporaryDirectory() as tmp, patch.dict('os.environ', {'DISPLAY': ':99', 'GH_TOKEN': 'unused'}):
            base = Path(tmp)
            args = gpui.command(base, base / 'verified', scene)
            self.assertIn('fixture:', (base / 'passwd').read_text())
        self.assertEqual(args[0:2], ['bwrap', '--unshare-all'])
        self.assertNotIn('--share-net', args)
        self.assertEqual(set(gpui.ENV), {'PATH', 'LANG', 'OMP_THREAD_LIMIT'})
        self.assertEqual(args[args.index('--bind') + 1:args.index('--bind') + 3], [base / 'out', '/out'])
        self.assertIn('--no-build', args)
        self.assertIn('--queue-preview', args)
        self.assertIn(gpui.DRIVER, args)
        self.assertNotIn(':99', args)


class DistributionTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.version = 'v1.2.3'
        self.archive = self.root / 'Jcode-1.2.3-linux-x86_64.tar.gz'
        self.member = 'Jcode-1.2.3-linux-x86_64/jcode-desktop'
        self.payload = b'test data, never executed'
        self.bundle()

    def bundle(self, *, copies=1, symlink=False):
        with tarfile.open(self.archive, 'w:gz') as bundle:
            bundle.addfile(tarfile.TarInfo('ignored-file'))
            for _ in range(copies):
                member = tarfile.TarInfo(self.member)
                if symlink:
                    member.type, member.linkname = tarfile.SYMTYPE, 'ignored-file'
                else:
                    member.size = len(self.payload)
                bundle.addfile(member, io.BytesIO(self.payload))
        self.pin = {'published_at': '2026-12-01T12:30:00Z', 'archive_sha256': common.sha256(self.archive),
                    'sha256': sha256(self.payload).hexdigest()}
        self.asset = dict(name=self.archive.name, state='uploaded', browser_download_url=packages.url(self.version),
                          digest='sha256:' + self.pin['archive_sha256'])
        self.release = dict(tag_name='desktop-v1.2.3', html_url=packages.ORIGIN + '/tag/desktop-v1.2.3',
                            draft=False, prerelease=False, published_at=self.pin['published_at'], assets=[self.asset])

    def test_generate_public_receipt_and_extract_only_the_pinned_file(self):
        pins = packages.public_pin(self.release, self.root)
        self.assertEqual(pins, {self.version: self.pin})
        self.assertEqual(set(self.root.iterdir()), {self.archive})
        binary = packages.unpack(self.root, self.version, self.pin, self.root)
        self.assertEqual(binary.read_bytes(), self.payload)
        self.assertEqual(set(self.root.iterdir()), {self.archive, binary})

    def test_public_source_only_no_drafts_betas_or_foreign_assets(self):
        for changes in ({'draft': True}, {'prerelease': True}, {'tag_name': 'desktop-v1.2.3-beta.1'},
                        {'html_url': 'https://example.org'}, {'assets': [self.asset, self.asset]},
                        {'assets': [self.asset | {'state': 'pending'}]}, {'assets': [self.asset | {'digest': None}]},
                        {'assets': [self.asset | {'browser_download_url': 'https://example.org/app'}]}):
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                packages.public_pin(self.release | changes, self.root)

    def test_mismatch_at_either_layer_prevents_execution(self):
        for key in ('archive_sha256', 'sha256'):
            with self.subTest(key=key), self.assertRaises(ValueError):
                packages.unpack(self.root, self.version, self.pin | {key: '0' * 64}, self.root)
        with self.assertRaises(ValueError):
            packages.validate({self.version: self.pin, 'v1.2.4': self.pin})

    def test_missing_duplicate_and_linked_members_are_rejected(self):
        for options in ({'copies': 0}, {'copies': 2}, {'symlink': True}):
            with self.subTest(options=options), self.assertRaises(ValueError):
                self.bundle(**options)
                packages.public_pin(self.release, self.root)
