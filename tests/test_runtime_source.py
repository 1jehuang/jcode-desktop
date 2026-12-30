"""Source preflight regressions. Native builds remain the full API compatibility gate."""
import importlib.util
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location('runtime_source', ROOT / 'scripts/verify-runtime-source.py')
RUNTIME = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(RUNTIME)


class RuntimeSourceTests(unittest.TestCase):
    def sources(self, close_event='MobileSessionCloseRequested { session_id: String, expires_at_ms: u64 }'):
        sources = {'Cargo.toml': '', 'crates/jcode-build-meta/Cargo.toml': ''}
        # Different Desktop crates request different features of the same SDK.
        requested = {}
        for path, package, features in RUNTIME.runtime_dependencies(ROOT):
            requested.setdefault((path, package), set()).update(features)
        for (path, package), features in requested.items():
            sources[path] = f'[package]\nname = "{package}"\n[features]\n' + ''.join(
                f'"{feature}" = []\n' for feature in sorted(features))
        sources.update({
            'crates/jcode-harness-api/src/events.rs': (
                'pub user_connected: bool\naccount_label: Option<String>\neffective_budget: Option<usize>\n'
                'pub struct HistoryTool {\npub tool: Option<HistoryTool>\nPeerUserMessage {\n'
                'SoftInterruptInjected { content: Option<String> }\n' + close_event
            ),
            'crates/jcode-sdk/src/client.rs': ('pub supports_inline_html: bool\npub supports_user_response: bool\n'
                                                'pub fn runtime_command(\npub fn history_snapshot('),
            'crates/jcode-sdk/src/local_bridge.rs': 'pub fn connect_to_daemon(',
            'crates/jcode-sdk/src/ssh.rs': 'pub supports_inline_html: bool\npub supports_user_response: bool',
            'crates/jcode-sdk/src/collections.rs': 'pub fn create_with_id(',
            'crates/jcode-harness-api/src/runtime_commands.rs': 'pub enum RuntimeCommand {',
            'crates/jcode-voice/src/lib.rs': 'pub mod dictation;\npub mod global;\npub use streaming_capture::',
        })
        return sources

    def test_current_desktop_dependencies_include_voice_and_target_specific_base(self):
        deps = RUNTIME.runtime_dependencies(ROOT)
        self.assertIn(('crates/jcode-voice/Cargo.toml', 'jcode-voice', ['voice-capture']), deps)
        self.assertGreater(sum(package == 'jcode-base' for _, package, _ in deps), 1)
        self.assertIn(('crates/jcode-core/Cargo.toml', 'jcode-core', []), deps)
        self.assertIn(('crates/jcode-sdk/Cargo.toml', 'jcode-sdk', ['local-bridge']), deps)

    def test_compatible_source_passes(self):
        manifests = RUNTIME.verify(ROOT, self.sources().__getitem__)
        self.assertIn('crates/jcode-voice/Cargo.toml', manifests)

    def test_missing_voice_manifest_fails_before_api_checks(self):
        sources = self.sources()
        del sources['crates/jcode-voice/Cargo.toml']
        def read(path):
            if path not in sources:
                raise ValueError(f'Missing required runtime source: {path}')
            return sources[path]
        with self.assertRaisesRegex(ValueError, 'jcode-voice/Cargo.toml'):
            RUNTIME.verify(ROOT, read)

    def test_every_known_api_boundary_is_required(self):
        for path in RUNTIME.API_REQUIREMENTS:
            with self.subTest(path=path):
                sources = self.sources()
                sources[path] = '// API absent in older runtime'
                with self.assertRaisesRegex(ValueError, 'Missing required runtime API'):
                    RUNTIME.verify(ROOT, sources.__getitem__)

    def test_required_runtime_metadata_fields_cannot_be_omitted(self):
        path = 'crates/jcode-harness-api/src/events.rs'
        for field in ('account_label: Option<String>', 'effective_budget: Option<usize>',
                      'pub struct HistoryTool', 'pub tool: Option<HistoryTool>', 'PeerUserMessage {',
                      'content: Option<String>'):
            with self.subTest(field=field):
                sources = self.sources()
                sources[path] = sources[path].replace(field, '')
                with self.assertRaisesRegex(ValueError, 'Missing required runtime API'):
                    RUNTIME.verify(ROOT, sources.__getitem__)

    def test_mobile_session_close_allows_reordered_fields(self):
        event = 'MobileSessionCloseRequested {\nexpires_at_ms: u64,\nsession_id: String,\n}'
        RUNTIME.verify(ROOT, self.sources(event).__getitem__)

    def test_mobile_session_close_requires_both_typed_fields_in_one_variant(self):
        for event in (
            '',
            'MobileSessionCloseRequested { session_id: String }',
            'MobileSessionCloseRequested { expires_at_ms: u64 }',
            'MobileSessionCloseRequested { session_id: StringId, expires_at_ms: u64 }',
            'MobileSessionCloseRequested { session_id: String, expires_at_ms: i64 }',
            'MobileSessionCloseRequested { session_id: String }, Other { expires_at_ms: u64 }',
            'MobileSessionCloseRequested { expires_at_ms: u64 }, '
            'MobileSessionCloseRequested { session_id: String }',
        ):
            with self.subTest(event=event):
                with self.assertRaisesRegex(ValueError, 'MobileSessionCloseRequested'):
                    RUNTIME.verify(ROOT, self.sources(event).__getitem__)

    def test_missing_capture_feature_fails(self):
        sources = self.sources()
        sources['crates/jcode-voice/Cargo.toml'] = '[package]\nname = "jcode-voice"\n'
        with self.assertRaisesRegex(ValueError, 'jcode-voice/voice-capture'):
            RUNTIME.verify(ROOT, sources.__getitem__)

    def test_wrong_dependency_package_fails(self):
        sources = self.sources()
        sources['crates/jcode-voice/Cargo.toml'] = '[package]\nname = "wrong-crate"\n'
        with self.assertRaisesRegex(ValueError, 'Runtime package mismatch'):
            RUNTIME.verify(ROOT, sources.__getitem__)

    def test_git_revision_read_does_not_read_dirty_checkout_files(self):
        with patch.object(RUNTIME.subprocess, 'check_output', return_value=b'committed source') as show:
            self.assertEqual(RUNTIME.runtime_reader(ROOT, 'a' * 40)('crates/example/src/lib.rs'), 'committed source')
        self.assertIn('show', show.call_args.args[0])
        self.assertEqual(show.call_args.args[0][-1], 'a' * 40 + ':crates/example/src/lib.rs')

    def test_mutable_revision_rejected(self):
        with self.assertRaisesRegex(ValueError, 'immutable'):
            RUNTIME.runtime_reader(ROOT, 'master')

    def test_missing_source_has_actionable_error(self):
        with tempfile.TemporaryDirectory() as directory:
            with self.assertRaisesRegex(ValueError, 'crates/jcode-voice/Cargo.toml'):
                RUNTIME.runtime_reader(directory)('crates/jcode-voice/Cargo.toml')

    def test_checkout_mismatch_fails_before_source_read(self):
        with patch.object(RUNTIME.subprocess, 'check_output', return_value='b' * 40), \
             patch.object(RUNTIME, 'verify') as verify:
            with self.assertRaises(SystemExit) as exit:
                RUNTIME.main(['--runtime', str(ROOT), '--expected-commit', 'a' * 40])
        self.assertEqual(exit.exception.code, 1)
        verify.assert_not_called()

    def test_dirty_exact_checkout_rejected(self):
        with patch.object(RUNTIME.subprocess, 'check_output', return_value='a' * 40), \
             patch.object(RUNTIME.subprocess, 'run', side_effect=subprocess.CalledProcessError(1, ['git', 'diff'])), \
             patch.object(RUNTIME, 'verify') as verify:
            with self.assertRaises(SystemExit) as exit:
                RUNTIME.main(['--runtime', str(ROOT), '--expected-commit', 'a' * 40])
        self.assertEqual(exit.exception.code, 1)
        verify.assert_not_called()


if __name__ == '__main__':
    unittest.main()
