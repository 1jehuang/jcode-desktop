import copy
from email import policy
from email.parser import BytesParser
import hashlib
import io
import json
import sys
import tempfile
import tomllib
from pathlib import Path
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'scripts'))
import discord_gallery
import post_discord_release as D
import refresh_discord_gallery as refresh
TAG = "desktop-v0.2.0"
WEBHOOK = "https://discord.com/api/webhooks/123/SECRET"


def manifest(tag=TAG):
    groups = D.PREPARE.expected_assets(tag)
    names = set(groups) | {"appcast.xml"}
    for values in groups.values():
        names.update(values)
    return dict(tag_name=tag, name=f"Jcode Desktop {tag[9:]}", draft=False,
                prerelease="-beta." in tag, assets=[dict(name=n, size=3, sha256=hashlib.sha256(b"abc").hexdigest(),
                browser_download_url=f"{D.WEBSITE}/releases/{tag}/{n}") for n in sorted(names)])


def release(repository=D.SOURCE_REPOSITORY, tag=TAG):
    return dict(id=42, tag_name=tag, draft=False, prerelease="-beta." in tag,
                published_at="2026-09-20T00:00:00Z", body="- Improved Desktop terminals.\n",
                html_url=f"https://github.com/{repository}/releases/tag/{tag}",
                assets=[dict(name=a["name"], state="uploaded") for a in manifest(tag)["assets"]]
                       + [dict(name="latest.json", state="uploaded")])


class DownloadRetryTests(unittest.TestCase):
    def test_transient_errors_retry_from_scratch(self):
        for error in (D.urllib.error.HTTPError("https://public", 502, "bad gateway", {}, None),
                      D.urllib.error.URLError("connection reset"),
                      D.http.client.IncompleteRead(b"partial"), TimeoutError()):
            with self.subTest(error=type(error).__name__), \
                    patch.object(D, "_verify_website_asset_once", side_effect=[error, None]) as read, \
                    patch.object(D.time, "sleep") as sleep:
                D.verify_website_asset({})
                self.assertEqual(read.call_count, 2)
                sleep.assert_called_once_with(1)

    def test_nontransient_and_integrity_errors_never_retry(self):
        for error in (ValueError("Website asset integrity mismatch"),
                      D.urllib.error.HTTPError("https://public", 404, "missing", {}, None)):
            with self.subTest(error=type(error).__name__), \
                    patch.object(D, "_verify_website_asset_once", side_effect=error) as read, \
                    patch.object(D.time, "sleep") as sleep:
                with self.assertRaises(type(error)):
                    D.verify_website_asset({})
                self.assertEqual(read.call_count, 1)
                sleep.assert_not_called()

    def test_retry_exhaustion_fails_closed(self):
        with patch.object(D, "_verify_website_asset_once", side_effect=TimeoutError) as read, \
                patch.object(D.time, "sleep") as sleep:
            with self.assertRaises(TimeoutError):
                D.verify_website_asset({})
            self.assertEqual(read.call_count, 3)
            self.assertEqual(sleep.call_count, 2)


class AnnouncementTests(unittest.TestCase):
    def setUp(self):
        self.fetch = self.enterContext(patch.object(D, "fetch_release", return_value=release()))
        self.verify = self.enterContext(patch.object(D, "verify_publication", return_value=release(D.PUBLIC_REPOSITORY)))
        self.gallery = self.enterContext(patch.object(D, "release_embeds", return_value=[]))
        self.post = self.enterContext(patch.object(D, "post_to_discord", return_value={"id": "100"}))
        self.mark = self.enterContext(patch.object(D, "mark_release_announced"))

    def announce(self, **kwargs):
        return D.announce_release(**(dict(repository=D.SOURCE_REPOSITORY, tag=TAG, token="token", webhook_url=WEBHOOK) | kwargs))

    def test_success_refetches_and_marks_only_source(self):
        latest = release() | {"body": "Concurrent edit\n<!-- other-marker -->"}
        self.fetch.side_effect = [release(), latest]
        self.assertEqual(self.announce(), "100")
        self.assertEqual(self.fetch.call_count, 2)
        self.assertEqual(self.mark.call_args.kwargs["release"], latest)
        self.assertEqual(self.mark.call_args.kwargs["repository"], D.SOURCE_REPOSITORY)
        self.gallery.assert_called_once_with("desktop", "v0.2.0")
        content = self.post.call_args.kwargs["content"]
        self.assertIn("Jcode Desktop 0.2.0", content)
        self.assertIn(D.PUBLIC_REPOSITORY, content)
        self.assertNotIn(f"/{D.SOURCE_REPOSITORY}/releases", content)

    def test_duplicate_skips_network_and_post(self):
        self.fetch.return_value["body"] += D.announcement_marker(TAG)
        self.assertIsNone(self.announce())
        self.gallery.assert_not_called()
        self.verify.assert_not_called()
        self.post.assert_not_called()
        self.mark.assert_not_called()

    def test_failed_post_never_marks(self):
        self.post.side_effect = RuntimeError("failed")
        with self.assertRaises(RuntimeError):
            self.announce()
        self.mark.assert_not_called()
        self.assertEqual(self.fetch.call_count, 1)

    def test_source_identity_and_publication_guard(self):
        for update in ({"draft": True}, {"published_at": None}, {"tag_name": "desktop-v0.1.0"},
                       {"html_url": "https://github.com/other/repo"}, {"prerelease": True}, {"id": "42"}):
            with self.subTest(update=update):
                self.fetch.return_value = release() | update
                with self.assertRaises(ValueError):
                    self.announce()
        self.post.assert_not_called()

    def test_invalid_tag_and_repository_never_fetch(self):
        for kwargs in ({"tag": "v0.2.0"}, {"tag": "desktop-v0.2.0\n"}, {"repository": D.PUBLIC_REPOSITORY}):
            with self.assertRaises(ValueError):
                self.announce(**kwargs)
        self.fetch.assert_not_called()

    def test_missing_public_release_and_failed_hash_never_post(self):
        for error in (ValueError("missing release"), ValueError("bad hash")):
            self.verify.side_effect = error
            with self.assertRaises(ValueError):
                self.announce()
        self.post.assert_not_called()
        self.mark.assert_not_called()

    def test_superseded_beta_does_not_post_or_mark(self):
        self.verify.return_value = None
        self.assertIsNone(self.announce())
        self.post.assert_not_called()
        self.mark.assert_not_called()

    def test_marker_failure_warns_without_secret_and_does_not_fail_post(self):
        self.mark.side_effect = RuntimeError(WEBHOOK)
        with patch("sys.stderr", new_callable=io.StringIO) as stderr:
            self.assertEqual(self.announce(), "100")
        self.assertIn("Do not rerun", stderr.getvalue())
        self.assertNotIn("SECRET", stderr.getvalue())

    def test_refetch_failure_is_also_safe_after_post(self):
        self.fetch.side_effect = [release(), RuntimeError(WEBHOOK)]
        with patch("sys.stderr", new_callable=io.StringIO) as stderr:
            self.assertEqual(self.announce(), "100")
        self.assertNotIn("SECRET", stderr.getvalue())
        self.mark.assert_not_called()

    def test_replaced_source_is_not_marked(self):
        self.fetch.side_effect = [release(), release() | {"id": 43}]
        with patch("sys.stderr", new_callable=io.StringIO):
            self.announce()
        self.mark.assert_not_called()


class PublicGuardTests(unittest.TestCase):
    def setUp(self):
        self.public = release(D.PUBLIC_REPOSITORY)
        self.live = manifest()
        self.fetch = self.enterContext(patch.object(D, "fetch_release", return_value=self.public))
        self.json = self.enterContext(patch.object(D, "request_json", return_value=self.live))
        self.verify = self.enterContext(patch.object(D, "verify_website_asset"))

    def test_live_immutable_metadata_and_all_hashes_checked_anonymously(self):
        self.assertEqual(D.verify_publication(TAG), self.public)
        self.fetch.assert_called_once_with(repository=D.PUBLIC_REPOSITORY, tag=TAG)
        self.assertEqual(self.verify.call_count, len(self.live["assets"]))
        self.assertEqual(self.json.call_count, 3)
        self.assertTrue(all("token" not in c.kwargs for c in self.json.call_args_list))

    def test_public_draft_unpublished_or_wrong_identity_rejected(self):
        for update in ({"draft": True}, {"published_at": None}, {"tag_name": "desktop-v0.1.0"},
                       {"html_url": release()["html_url"]}, {"prerelease": True}):
            self.fetch.return_value = self.public | update
            with self.assertRaises(ValueError):
                D.verify_publication(TAG)
        self.verify.assert_not_called()

    def test_missing_public_release_rejected(self):
        self.fetch.side_effect = RuntimeError("404")
        with self.assertRaises(RuntimeError):
            D.verify_publication(TAG)
        self.json.assert_not_called()

    def test_live_wrong_tag_rejected(self):
        self.json.return_value = manifest("desktop-v0.2.1")
        with self.assertRaisesRegex(ValueError, "does not advertise"):
            D.verify_publication(TAG)

    def test_superseded_beta_skips_gracefully_only_with_valid_stable_metadata(self):
        beta = "desktop-v0.1.0-beta.30"
        self.fetch.side_effect = [release(D.PUBLIC_REPOSITORY, beta), self.public]
        self.assertIsNone(D.verify_publication(beta))
        self.verify.assert_not_called()
        self.fetch.side_effect = [release(D.PUBLIC_REPOSITORY, beta), self.public | {"prerelease": True}]
        with self.assertRaises(ValueError):
            D.verify_publication(beta)

    def test_invalid_manifest_metadata_rejected(self):
        for update in ({"draft": True}, {"prerelease": True}, {"name": "Jcode CLI"}, {"assets": []}):
            self.json.return_value = self.live | update
            with self.assertRaises(ValueError):
                D.verify_publication(TAG)

    def test_invalid_asset_metadata_rejected(self):
        for update in ({"size": 0}, {"sha256": "bad"}, {"browser_download_url": "https://example.com/package"}):
            bad = copy.deepcopy(self.live)
            bad["assets"][0].update(update)
            self.json.return_value = bad
            with self.assertRaises(ValueError):
                D.verify_publication(TAG)

    def test_immutable_manifest_mismatch_rejected(self):
        self.json.side_effect = [self.live, self.live | {"assets": [a | {"size": 4} for a in self.live["assets"]]}]
        with self.assertRaisesRegex(ValueError, "manifests differ"):
            D.verify_publication(TAG)
        self.verify.assert_not_called()

    def test_missing_public_assets_rejected(self):
        self.public["assets"].pop()
        with self.assertRaisesRegex(ValueError, "incomplete"):
            D.verify_publication(TAG)
        self.verify.assert_not_called()

    def test_channel_change_during_verification_rejected(self):
        self.json.side_effect = [self.live, self.live, manifest("desktop-v0.2.1")]
        with self.assertRaisesRegex(ValueError, "changed during"):
            D.verify_publication(TAG)

    def test_bad_hash_rejected(self):
        self.verify.side_effect = ValueError("integrity")
        with self.assertRaises(ValueError):
            D.verify_publication(TAG)


class BetaBehindStableGuardTests(unittest.TestCase):
    beta = "desktop-v0.6.6-beta.19"
    stable = "desktop-v0.6.5"

    def setUp(self):
        self.requested = manifest(self.beta)
        self.live = manifest(self.stable)
        self.public = release(D.PUBLIC_REPOSITORY, self.beta)
        self.stable_public = release(D.PUBLIC_REPOSITORY, self.stable)
        self.fetch = self.enterContext(patch.object(D, "fetch_release", side_effect=self.fetch_release))
        self.json = self.enterContext(patch.object(D, "request_json", side_effect=self.request_json))
        self.verify = self.enterContext(patch.object(D, "verify_website_asset"))
        self.post = self.enterContext(patch.object(D, "post_to_discord"))
        self.mark = self.enterContext(patch.object(D, "mark_release_announced"))

    def fetch_release(self, *, repository, tag, **kwargs):
        if repository == D.SOURCE_REPOSITORY:
            return release(repository, tag)
        if tag == self.beta:
            return self.public
        if tag == self.stable:
            return self.stable_public
        self.fail(f"Unexpected release fetch: {repository} {tag}")

    def request_json(self, url, **kwargs):
        self.assertFalse(kwargs.get("token"), "Public verification must be anonymous")
        if url == f"{D.WEBSITE}/latest.json":
            return copy.deepcopy(self.live)
        if url == f"https://github.com/{D.PUBLIC_REPOSITORY}/releases/download/{self.beta}/latest.json":
            return copy.deepcopy(self.requested)
        self.fail(f"Unexpected metadata URL: {url}")

    def assert_announcement_rejected(self):
        with self.assertRaises((ValueError, RuntimeError)):
            D.announce_release(repository=D.SOURCE_REPOSITORY, tag=self.beta,
                               token="token", webhook_url=WEBHOOK)
        self.post.assert_not_called()
        self.mark.assert_not_called()

    def test_newer_beta_verifies_immutable_manifest_and_every_versioned_asset(self):
        original = copy.deepcopy(self.live)
        self.assertEqual(D.verify_publication(self.beta), self.public)
        self.assertEqual(self.live, original, "Verifying a beta must not promote it")
        self.assertEqual([call.args[0] for call in self.verify.call_args_list], self.requested["assets"])
        urls = [call.args[0] for call in self.json.call_args_list]
        self.assertEqual(urls.count(f"{D.WEBSITE}/latest.json"), 2)
        self.assertIn(f"https://github.com/{D.PUBLIC_REPOSITORY}/releases/download/{self.beta}/latest.json", urls)
        for call in self.verify.call_args_list:
            self.assertTrue(call.args[0]["browser_download_url"].startswith(f"{D.WEBSITE}/releases/{self.beta}/"))

    def test_unrelated_stable_uses_identity_not_requested_platform_schema(self):
        # A historical stable can have a different platform matrix from this beta.
        self.live["assets"] = []
        self.assertEqual(D.verify_publication(self.beta), self.public)
        self.assertEqual(self.verify.call_count, len(self.requested["assets"]))

    def test_beta_already_live_keeps_full_verification(self):
        self.live = copy.deepcopy(self.requested)
        self.assertEqual(D.verify_publication(self.beta), self.public)
        self.assertEqual(self.verify.call_count, len(self.requested["assets"]))

    def test_same_version_or_newer_stable_supersedes_beta(self):
        for stable in ("desktop-v0.6.6", "desktop-v0.6.7", "desktop-v0.10.0"):
            with self.subTest(stable=stable):
                self.stable = stable
                self.live = manifest(stable)
                self.stable_public = release(D.PUBLIC_REPOSITORY, stable)
                self.assertIsNone(D.verify_publication(self.beta))
        self.verify.assert_not_called()

    def test_malformed_or_inconsistent_live_identity_never_posts(self):
        for update in ({"tag_name": "not-a-desktop-release"}, {"tag_name": "desktop-v0.6.5\n"},
                       {"prerelease": True}, {"prerelease": None}, {"draft": True},
                       {"name": "Jcode CLI"}):
            with self.subTest(update=update):
                self.live = manifest(self.stable) | update
                self.assert_announcement_rejected()

    def test_different_live_beta_never_posts(self):
        self.live = manifest("desktop-v0.6.6-beta.20")
        self.assert_announcement_rejected()

    def test_unpublished_or_inconsistent_stable_public_metadata_never_posts(self):
        for update in ({"prerelease": True}, {"draft": True}, {"published_at": None},
                       {"tag_name": "desktop-v0.6.4"}):
            with self.subTest(update=update):
                self.stable_public = release(D.PUBLIC_REPOSITORY, self.stable) | update
                self.assert_announcement_rejected()

    def test_requested_manifest_failures_never_post(self):
        original = copy.deepcopy(self.requested)
        for update in ({"tag_name": self.stable}, {"prerelease": False}, {"draft": True},
                       {"name": "other"}, {"assets": []},
                       {"assets": original["assets"] + [original["assets"][0]]}):
            with self.subTest(update=update):
                self.requested = original | update
                self.assert_announcement_rejected()

    def test_missing_requested_public_asset_never_posts(self):
        self.public["assets"].pop(0)
        self.assert_announcement_rejected()

    def test_invalid_requested_asset_metadata_never_posts(self):
        for update in ({"size": 0}, {"sha256": "invalid"},
                       {"browser_download_url": f"{D.WEBSITE}/releases/{self.stable}/package"}):
            with self.subTest(update=update):
                self.requested = manifest(self.beta)
                self.requested["assets"][0].update(update)
                self.assert_announcement_rejected()

    def test_requested_asset_hash_failure_never_posts(self):
        self.verify.side_effect = ValueError("Website asset integrity mismatch")
        self.assert_announcement_rejected()

    def test_requested_manifest_fetch_failure_never_posts(self):
        original = self.request_json

        def fetch(url, **kwargs):
            if "/releases/download/" in url:
                raise RuntimeError("Unavailable immutable manifest")
            return original(url, **kwargs)

        self.json.side_effect = fetch
        self.assert_announcement_rejected()

    def test_live_channel_change_during_beta_hash_verification_never_posts(self):
        def change_channel(asset):
            self.live = manifest("desktop-v0.6.7")

        self.verify.side_effect = change_channel
        self.assert_announcement_rejected()


class FormattingAndTransportTests(unittest.TestCase):
    def test_beta_download_link_targets_public_release_not_stable_landing_page(self):
        tag = "desktop-v0.6.6-beta.19"
        url = release(D.PUBLIC_REPOSITORY, tag)["html_url"]
        message = D.format_message(tag=tag, body="- Beta improvements", url=url)
        self.assertIn(f"Download beta: <{url}>", message)
        self.assertNotIn(f"Download beta: <{D.WEBSITE}>", message)

    def test_notes_limit_links_version_comments_and_mentions(self):
        for body in ("", "- " + "x" * 10000, "- @everyone <@123> <!-- secret -->\n- Fix terminals"):
            message = D.format_message(tag=TAG, body=body, url=release(D.PUBLIC_REPOSITORY)["html_url"])
            self.assertLessEqual(len(message), 2000)
            self.assertIn("Jcode Desktop 0.2.0", message)
            self.assertIn(D.WEBSITE, message)
            self.assertIn(release(D.PUBLIC_REPOSITORY)["html_url"], message)
            self.assertNotIn("secret", message)
            self.assertNotIn("@everyone", message)
            self.assertNotIn("<@123>", message)
        self.assertNotIn("old feature", D.release_notes_for_discord("Fix\n## Previous releases\nold feature"))

    def test_actual_changelog_shape_uses_current_feature_bullets_only(self):
        body = """## What's new

### Jcode Desktop 0.2.1

- Native document panels.
- Integrated terminal support.
  Includes clipboard and image scrollback.

Downloads are available at https://jcode.sh/desktop after all platform builds and public download checks pass.

## Previous update

- Older session tabs.

Development builds additionally report uncommitted files.
"""
        notes = D.release_notes_for_discord(body)
        self.assertEqual(notes, "- Native document panels.\n- Integrated terminal support.\n  Includes clipboard and image scrollback.")
        message = D.format_message(tag="desktop-v0.2.1", body=body,
                                   url=release(D.PUBLIC_REPOSITORY, "desktop-v0.2.1")["html_url"])
        self.assertEqual(message.count("Jcode Desktop 0.2.1"), 1)
        for unwanted in ("What's new", "Previous update", "Older session", "after all", "Development builds"):
            self.assertNotIn(unwanted, message)

    def test_repository_changelog_excludes_historical_and_pending_text(self):
        body = (ROOT / "CHANGELOG.md").read_text()
        notes = D.release_notes_for_discord(body)
        current, history = body.split("## Previous releases", 1)
        version = tomllib.loads((ROOT / "Cargo.toml").read_text())["package"]["version"]
        self.assertIn(f"### Jcode Desktop {version}", current)
        self.assertIn("### Jcode Desktop 0.2.1", history)
        expected = [line for line in current.splitlines() if line.startswith("- ")]
        self.assertTrue(expected)
        self.assertEqual(notes.splitlines(), expected)
        for old_highlight in (line for line in history.splitlines() if line.startswith("- ")):
            self.assertNotIn(old_highlight, notes.splitlines())
        self.assertNotIn("0.2.1", notes)
        self.assertNotIn("Downloads are available", notes)
        self.assertNotIn("###", notes)

    def test_marker_preserves_body_exactly_and_is_idempotent(self):
        source = release() | {"body": "Notes  \n<!-- other -->\n"}
        with patch.object(D, "request_json") as request:
            D.mark_release_announced(repository=D.SOURCE_REPOSITORY, release=source, tag=TAG, token="token")
            body = request.call_args.kwargs["payload"]["body"]
            self.assertTrue(body.startswith(source["body"]))
            self.assertIn(D.announcement_marker(TAG), body)
            request.reset_mock()
            D.mark_release_announced(repository=D.SOURCE_REPOSITORY, release=source | {"body": body}, tag=TAG, token="token")
            request.assert_not_called()

    def test_discord_wait_and_no_mentions(self):
        with patch.object(D, "request_json", return_value={"id": "1"}) as request:
            D.post_to_discord(webhook_url=WEBHOOK + "?wait=false", content="@everyone")
        self.assertTrue(request.call_args.args[0].endswith("?wait=true"))
        self.assertEqual(request.call_args.kwargs["payload"]["allowed_mentions"], {"parse": []})

    def test_webhook_failure_never_exposes_secret(self):
        with patch.object(D, "request_json", side_effect=RuntimeError(WEBHOOK)):
            with self.assertRaises(RuntimeError) as error:
                D.post_to_discord(webhook_url=WEBHOOK, content="test")
        self.assertNotIn("SECRET", str(error.exception))
        self.assertTrue(error.exception.__suppress_context__)

    def test_discord_requires_message_id(self):
        with patch.object(D, "request_json", return_value={}):
            with self.assertRaises(RuntimeError):
                D.post_to_discord(webhook_url=WEBHOOK, content="test")

    def test_cli_logs_successful_tag_and_message_id_not_webhook(self):
        with patch("sys.argv", ["script", "--tag", TAG]), patch.dict(D.os.environ, {"GH_TOKEN": "token", "DISCORD_RELEASE_WEBHOOK": WEBHOOK}), patch.object(D, "announce_release", return_value="1234567890"), patch("sys.stdout", new_callable=io.StringIO) as stdout:
            self.assertEqual(D.main(), 0)
            self.assertIn(f"Posted {TAG} to Discord as message 1234567890", stdout.getvalue())
            self.assertNotIn("SECRET", stdout.getvalue())

    def test_cli_does_not_log_untrusted_message_id_or_claim_skipped_post(self):
        for message_id in (None, WEBHOOK):
            with patch("sys.argv", ["script", "--tag", TAG]), patch.dict(D.os.environ, {"GH_TOKEN": "token", "DISCORD_RELEASE_WEBHOOK": WEBHOOK}), patch.object(D, "announce_release", return_value=message_id), patch("sys.stdout", new_callable=io.StringIO) as stdout:
                self.assertEqual(D.main(), 0)
                self.assertNotIn("SECRET", stdout.getvalue())
                self.assertNotIn("Posted", stdout.getvalue())

    def test_cli_failure_never_logs_exception_url(self):
        with patch("sys.argv", ["script", "--tag", TAG]), patch.dict(D.os.environ, {"GH_TOKEN": "token", "DISCORD_RELEASE_WEBHOOK": WEBHOOK}), patch.object(D, "announce_release", side_effect=RuntimeError(WEBHOOK)), patch("sys.stderr", new_callable=io.StringIO) as stderr:
            self.assertEqual(D.main(), 1)
            self.assertNotIn("SECRET", stderr.getvalue())

    def test_asset_verifier_hash_and_size(self):
        asset = manifest()["assets"][0]
        with patch.object(D.urllib.request, "urlopen", return_value=io.BytesIO(b"abc")):
            D.verify_website_asset(asset)
        for bad in (asset | {"size": 4}, asset | {"sha256": "0" * 64}):
            with patch.object(D.urllib.request, "urlopen", return_value=io.BytesIO(b"abc")):
                with self.assertRaises(ValueError):
                    D.verify_website_asset(bad)


class StableGalleryTests(unittest.TestCase):
    mid = '123456789012345678'
    args = dict(repository=D.SOURCE_REPOSITORY, token='token', webhook_url=WEBHOOK)
    cards = [dict(slug=slug, title=slug.title(), description='Before and after', sha256='a' * 64)
             for slug in ('queue', 'history')]

    def setUp(self):
        self.source = release()
        self.live = manifest()
        self.message = dict(id=self.mid, webhook_id='123')
        self.methods = []
        self.downloads = self.writes = 0
        self.package = b'abc'
        self.catalog = self.enterContext(patch.object(discord_gallery, 'catalog', return_value={}))
        self.files = self.enterContext(patch.object(D, 'release_attachments', return_value=[]))
        self.enterContext(patch.object(D.NOTES, 'notes_for_tag', return_value={'source': 'none'}))
        self.enterContext(patch.object(D.urllib.request, 'urlopen', side_effect=self.fake_http))
        self.enterContext(patch('sys.stdout', new_callable=io.StringIO))

    def fake_http(self, req, timeout):
        url, method = req.full_url, req.get_method()
        tag = self.source['tag_name']
        source = f'https://api.github.com/repos/{D.SOURCE_REPOSITORY}/releases'
        if url.startswith(source + '/'):
            self.assertEqual(req.get_header('Authorization'), 'Bearer token')
            if method == 'PATCH':
                self.assertEqual(url, source + '/42')
                self.writes += 1
                self.source.update(json.loads(req.data))
            return io.BytesIO(json.dumps(self.source).encode())
        self.assertIsNone(req.get_header('Authorization'))
        if url == f'https://api.github.com/repos/{D.PUBLIC_REPOSITORY}/releases/tags/{tag}':
            data = release(D.PUBLIC_REPOSITORY, tag)
        elif url in (f'{D.WEBSITE}/latest.json',
                     f'https://github.com/{D.PUBLIC_REPOSITORY}/releases/download/{tag}/latest.json'):
            data = self.live
        elif url.startswith(f'{D.WEBSITE}/releases/{tag}/'):
            self.downloads += 1
            return io.BytesIO(self.package)
        elif url.startswith(WEBHOOK):
            self.methods.append(method)
            if method == 'POST':
                self.assertEqual(url, WEBHOOK + '?wait=true')
                mime = req.get_header('Content-type')
                if mime.startswith('multipart/'):
                    raw = f'Content-Type: {mime}\r\n\r\n'.encode() + req.data
                    payload, image = BytesParser(policy=policy.default).parsebytes(raw).iter_parts()
                    self.file = image.get_payload(decode=True)
                    self.message.update(json.loads(payload.get_payload(decode=True)))
                else:
                    self.message.update(json.loads(req.data))
            else:
                self.assertEqual(url, f'{WEBHOOK}/messages/{self.mid}')
                if method == 'PATCH':
                    self.edited = json.loads(req.data)
                    self.message.update(self.edited)
            data = self.message
        else:
            self.fail(f'Unexpected request to {url}')
        return io.BytesIO(json.dumps(data).encode())

    def test_matching_gallery_shares_verified_post_with_files_and_receipt(self):
        self.catalog.return_value = {'desktop': {'v0.2.0': self.cards, 'v0.2.1': self.cards[:1]},
                                     'jcode': {'v0.2.0': self.cards[:1]}}
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / 'local.png'
            path.write_bytes(b'local file')
            self.files.return_value = [path]
            self.assertEqual(D.announce_release(tag=TAG, **self.args), self.mid)
            self.assertIsNone(D.announce_release(tag=TAG, **self.args))
        self.assertEqual(self.file, b'local file')
        self.assertEqual(self.message['allowed_mentions'], {'parse': []})
        self.assertEqual([e['title'] for e in self.message['embeds']], ['Queue', 'History'])
        self.assertEqual(self.message['embeds'][0]['url'],
                         'https://jcode.sh/desktop/updates#visual-desktop-v0.2.0-queue')
        self.assertIn('/discord/desktop/v0.2.0/history.png?v=', self.message['embeds'][1]['image']['url'])
        self.assertIn(D.gallery.receipt('desktop', TAG, self.mid, self.message['content']), self.source['body'])
        self.assertFalse(refresh.refresh(tag=TAG, **self.args))
        self.assertEqual(self.methods, ['POST', 'GET'])
        self.assertEqual(self.writes, 1)
        self.assertEqual(self.downloads, len(self.live['assets']))

    def test_late_review_reverifies_hashes_only_before_a_real_embed_edit(self):
        self.catalog.return_value = {'jcode': {'v0.2.0': self.cards}, 'desktop': {'v0.2.1': self.cards}}
        D.announce_release(tag=TAG, **self.args)
        self.assertNotIn('embeds', self.message)
        self.assertFalse(refresh.refresh(**self.args))
        self.assertEqual(self.methods, ['POST'])
        self.catalog.return_value = {'desktop': {'v0.2.0': self.cards}}
        self.message['attachments'] = [{'id': '1'}]
        self.assertTrue(refresh.refresh(**self.args))
        self.assertEqual(self.edited, {'embeds': D.release_embeds('desktop', 'v0.2.0'),
                                       'allowed_mentions': {'parse': []}})
        self.message['embeds'][0]['image'].update(width=42, proxy_url='https://proxy.invalid')
        self.assertFalse(refresh.refresh(tag=TAG, **self.args))
        self.assertEqual(self.methods, ['POST', 'GET', 'GET', 'PATCH', 'GET'])
        self.assertEqual(self.writes, 1)
        self.assertEqual(self.downloads, 2 * len(self.live['assets']))

    def test_legacy_unpublished_mismatched_or_nonlive_releases_cannot_edit(self):
        D.announce_release(tag=TAG, **self.args)
        self.catalog.return_value = {'desktop': {'v0.2.0': self.cards}}
        body = self.source['body']
        with patch.dict(self.source, body=D.announcement_marker(TAG)):
            self.assertFalse(refresh.refresh(**self.args))
        for update in ({'prerelease': True}, {'draft': True}, {'published_at': None}, {'body': body * 2},
                       {'body': body.replace(self.mid, '1/2')}, {'body': body.replace('gallery:desktop:', 'gallery:jcode:')},
                       {'body': body.replace(D.announcement_marker(TAG), '')}):
            with patch.dict(self.source, update), self.assertRaises(ValueError):
                refresh.refresh(**self.args)
        for changes in (dict(tag='desktop-v0.2.1'), dict(tag='desktop-v0.2.1-beta.1'),
                        dict(repository=D.PUBLIC_REPOSITORY), dict(webhook_url=WEBHOOK + '/messages/123')):
            with self.assertRaises(ValueError):
                refresh.refresh(**(self.args | changes))
        self.assertEqual(self.methods, ['POST'])

    def test_message_or_manifest_changes_abort_without_patch_or_repost(self):
        D.announce_release(tag=TAG, **self.args)
        self.catalog.return_value = {'desktop': {'v0.2.0': self.cards}}
        for update in ({'id': 'other'}, {'webhook_id': 'other'}, {'content': '## Jcode Desktop 0.2.1'}):
            with patch.dict(self.message, update), self.assertRaises(ValueError):
                refresh.refresh(**self.args)
        self.package = b'mismatch'
        with self.assertRaisesRegex(ValueError, 'integrity'):
            refresh.refresh(**self.args)
        self.assertEqual(self.methods, ['POST'] + ['GET'] * 4)
        self.assertEqual(self.writes, 1)

    def test_beta_never_reads_or_records_gallery(self):
        beta = 'desktop-v0.2.1-beta.1'
        self.source = release(tag=beta)
        self.live = manifest(beta)
        D.announce_release(tag=beta, **self.args)
        self.catalog.assert_not_called()
        self.assertNotIn('embeds', self.message)
        self.assertNotIn(D.gallery.RECEIPT, self.source['body'])
        self.assertIn(D.announcement_marker(beta), self.source['body'])


class WorkflowContractTests(unittest.TestCase):
    def test_gallery_refresh_has_no_source_writes_or_announcement_path(self):
        text = (ROOT / '.github/workflows/discord-gallery.yml').read_text()
        for expected in ('schedule:', 'workflow_dispatch:', 'contents: read', 'persist-credentials: false',
                         "github.repository == '1jehuang/jcode-desktop'", 'refs/heads/main', 'refresh_discord_gallery.py'):
            self.assertIn(expected, text)
        self.assertNotIn('post_discord_release.py', text)
        self.assertNotIn('contents: write', text)

    def test_standalone_manual_only_source_write_and_per_tag_serialization(self):
        text = (ROOT / ".github/workflows/discord-release.yml").read_text()
        self.assertIn("  workflow_dispatch:", text)
        self.assertNotRegex(text, r"(?m)^  (release|push|workflow_run):")
        for required in ("contents: write", "group: desktop-discord-release-${{ inputs.tag }}", "cancel-in-progress: false", "ref: main", "persist-credentials: false", "${{ secrets.DISCORD_RELEASE_WEBHOOK }}", "${{ github.token }}", '--tag "$RELEASE_TAG"', "if: failure()", "::warning::"):
            self.assertIn(required, text)

    def test_publisher_dispatch_after_website_verification_and_nonblocking(self):
        text = (ROOT / ".github/workflows/publish-public-release.yml").read_text()
        self.assertLess(text.index("digest.hexdigest()"), text.index("gh workflow run discord-release.yml"))
        self.assertIn("id: website_verification", text)
        self.assertIn("steps.website_verification.outcome == 'success'", text)
        discord = text[text.index("      - name: Dispatch verified public Desktop Discord announcement"):]
        self.assertIn("continue-on-error: true", discord)
        self.assertIn("--ref main", discord)
        self.assertIn('tag="$RELEASE_TAG"', discord)
        self.assertIn("steps.discord_dispatch.outcome == 'failure'", discord)
        self.assertIn("::warning::", discord)
        self.assertIn("macos-public-release-verify.yml", text)


if __name__ == "__main__":
    unittest.main()


class ReleaseAttachmentTests(unittest.TestCase):
    def git(self, root, *args):
        import subprocess
        subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", *args], cwd=root, check=True, capture_output=True)

    def test_only_new_images_since_previous_release(self):
        import tempfile
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            discord = root / "changelog/discord"
            discord.mkdir(parents=True)
            self.git(root, "init", "-q")
            (discord / "desktop-old.png").write_bytes(b"old")
            self.git(root, "add", ".")
            self.git(root, "commit", "-qm", "old")
            self.git(root, "tag", "desktop-v0.1.0")
            (discord / "desktop-new.png").write_bytes(b"new")
            (discord / "notes.txt").write_text("x")
            self.git(root, "add", ".")
            self.git(root, "commit", "-qm", "new")
            self.git(root, "tag", "desktop-v0.2.0")
            self.assertEqual([p.name for p in D.release_attachments("desktop-v0.2.0", root=root)], ["desktop-new.png"])
            self.assertEqual(D.release_attachments("desktop-v9.9.9", root=root), [])

    def test_multipart_carries_payload_and_files(self):
        import tempfile
        with tempfile.TemporaryDirectory() as tmp:
            image = Path(tmp) / 'we"ird.png'
            image.write_bytes(b"PNGDATA")
            body, content_type = D.build_multipart({"content": "hi"}, [image])
            self.assertIn("multipart/form-data", content_type)
            self.assertIn(b'"content": "hi"', body)
            self.assertIn(b'filename="we_ird.png"', body)
            self.assertIn(b"PNGDATA", body)
