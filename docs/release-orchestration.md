# One-command Desktop releases

From a clean, reviewed checkout of current `origin/main`, on Linux or macOS:

```sh
python3 scripts/release-desktop.py 0.3.1 --apply
```

Without `--apply`, the command only checks the source/pins and reports its plan.
Prerequisites: Python 3.11+, Git with release history, authenticated `gh` with
repository contents/actions write access, and configured signing, public-release,
and Discord secrets on GitHub. Fetch and review main before invoking the command.
A new version must resolve to the current remote main SHA. Existing versions resume
their original immutable commit, regardless of how main has subsequently advanced.

## Choosing the version

Desktop uses SemVer tags `desktop-vMAJOR.MINOR.PATCH[-beta.N]`. Pick the bump
from the user-visible changes since the last stable tag, not from commit count.
When changes span several levels, the highest level wins.

| Bump | Example | Use when the release contains |
| --- | --- | --- |
| Patch | 0.3.3 to 0.3.4 | Only fixes, performance work, visual polish, copy changes, new themes, and small additions to existing surfaces. No new workflow a user would need announced, and no saved-state, config, or applet API change that needs migration. |
| Minor | 0.3.4 to 0.4.0 | A new headline feature or panel, a redesign of an existing workflow (onboarding, sidebar, composer), a new supported platform or architecture, a Jcode runtime pin that requires newer CLI/SDK protocol behavior, or any saved-state, config, keybinding, or applet API change. While Desktop is 0.x, breaking changes also go here, with a migration and a `#### Fixes` or `#### Improvements` note describing it. |
| Major | 0.x to 1.0.0 | Reserved for an explicit stability declaration by the maintainer. After 1.0, a major bump means an incompatible change to saved data, config, the applet API, or supported platforms without automatic migration. Never pick major on your own. |

Rule of thumb: if the CHANGELOG entry needs a `#### Themes` section with a new
headline capability, it is at least a minor release. If every bullet belongs
under `#### Fixes` or small `#### Improvements`, it is a patch.

Betas are prereleases of the next intended version. Automatic betas from
`scripts/auto-release.py` continue the current line (`0.3.4-beta.1`,
`-beta.2`, ...). An explicit release may promote a beta line to its stable
version, or start a new minor/major line. Skipping versions, reusing a published
version, or going backwards is rejected by `release-desktop.py`.

## Release notes

Every stable release needs a curated `### Jcode Desktop X.Y.Z` section at the top
of `CHANGELOG.md` (optional one-line headline, then `#### Themes`,
`#### Highlights`, `#### Improvements`, `#### Fixes` bullet lists). Move the
previously current release under `## Previous releases`. `release-desktop.py`
refuses a new stable tag whose commit lacks that section.

`scripts/release_notes.py TAG` renders the notes used everywhere a release is
announced: the public GitHub release page, the Discord announcement, and the
in-app updates panel all read the same `CHANGELOG.md` section. Betas without a
curated section fall back to user-visible commit subjects since the previous
tag, so automatic betas still carry notes. Preview before tagging:

```sh
python3 scripts/release_notes.py desktop-v0.3.4 --limit 1850
```

### Public before/after comparisons

The read-only `discord-gallery.yml` postflight and the scheduling policy script
`scripts/auto-release.py` do not change the app or its packaging. Edits to
these alone do not reserve a new beta. The coordinator still runs its tests
on each push, and all build and publication workflows remain release inputs.

For changes that are easier to see than describe, plan a reproducible offline
fixture alongside the changelog bullet. **After** the stable tag passes public
acceptance, follow [Desktop release visuals](release-visuals.md) to pin the two
public Linux packages, capture them and hand off the reviewed pair for the
[illustrated changelog](https://jcode.sh/releases). The release command prints
the version-specific recipe directory at that point. No comparison is required
for a text-only change. The visual postflight never launches an app in a
release job or uploads screenshots.

`python3 scripts/release_visuals/render.py --validate` checks the versioned
recipes offline with the same `CHANGELOG.md` parser as release notes. The
existing release suite runs these checks automatically. Unlike the in-app
Theme shots below, public comparison images do **not** go in `assets/`.

### Theme screenshots

The in-app updates panel numbers each `#### Themes` bullet and shows a product
screenshot under it. Screenshots are part of the release notes and must be
updated whenever the Themes change:

1. In `scripts/changelog_shots.py`, add an entry to `SHOTS` for the new version.
   Give one shot per theme, numbered to match the bullet order, with the
   `scripts/screenshot.py` fixture flags that show the feature and a crop box.
2. Render them with `python3 scripts/changelog_shots.py X.Y.Z --build`. This
   uses the offline fixture on a private Xvfb, so no credentials or real
   sessions are captured. Output goes to `assets/changelog/X.Y.Z/N-name.png`.
3. Open every PNG and check the crop shows the feature and nothing private.
   Then check the panel with
   `python3 scripts/screenshot.py --changelog --size 1440x1600 target/changelog.png`.
4. Commit the PNGs with the `CHANGELOG.md` section.

A theme without a matching `N-*.png` renders as text only, so a missing
screenshot never blocks a release. `CHANGELOG.md` never references the images,
so GitHub and Discord notes are unchanged.

## What the command owns

1. Validate the explicit version against all four source manifests and consistent
   immutable runtime pins. A new version must be exactly one SemVer step past the
   latest tag (see Choosing the version), and a new stable version must have its
   `CHANGELOG.md` section.
2. For a new version, reject other active release pipelines, dirty or stale checkouts,
   then run the complete Python release contract suite before creating an atomic tag.
3. Observe tag-triggered macOS and cross-platform builds. If using `GITHUB_TOKEN`,
   which cannot trigger tag-push workflows, dispatch missing workflows after a
   90-second discovery window. macOS, Linux, Windows and FreeBSD still build in parallel.
4. Wait for both complete build workflows, the public-download publisher, actual
   downloaded macOS installation/Gatekeeper acceptance, and the Discord announcement.
   A green build is not reported as a completed public release.
5. Fetch the actual `https://jcode.sh/desktop/latest.json` for stable releases and
   require the exact tag, non-draft/non-prerelease flags, complete unique asset
   set, valid sizes/hashes and exact versioned download URLs. A stale website
   channel is a failure even if all workflow runs are green. Betas instead verify
   their versioned manifest because they intentionally do not displace stable.

The existing workflows remain the sole owners of signing, native smoke gates,
checksums, staging, anonymous-download verification and promotion. No bypass,
tag move, unconditional retry, or manual asset upload is introduced. Main's
private-draft transport remains independent of Actions artifact storage quota.

Run names identify downstream work with its exact version. Build runs additionally
require the exact tag and SHA. The latest matching attempt wins, never a stale
successful attempt when a newer one failed. Skipped/cancelled/failed gates stop
with the run URL. The orchestrator never cancels remote work on interruption.

## Resume and failures

Re-run the same command after interruption. Dispatch intents persist under
`.git/desktop-releases/` and a POSIX advisory lock prevents simultaneous local
owners in the same checkout. Run discovery supports pagination. An ambiguous
failed dispatch is deliberately not automatically repeated after resume: inspect
GitHub, explicitly dispatch only if no run exists, and resume monitoring. Use one
release operator/checkout at a time, since GitHub does not offer an atomic
check-and-dispatch transaction across separate machines.

The default wait deadline is four hours. `--timeout-minutes` and `--poll-seconds`
change monitoring only, not workflow gates. If a gate fails, diagnose it and
explicitly rerun the failed job/workflow, then resume. If publisher/acceptance/
announcement dispatches are missing, inspect the responsible workflow rather
than bypassing it. Older releases without versioned downstream run names cannot
be automatically correlated by this command and require their existing recovery
procedures. A Discord failure is reported separately by its workflow and does not
unpublish already verified downloads, but the full orchestration exits nonzero.

## September 20, 2026 measurements

Read-only GitHub job measurements, not estimated local compile times:

| Workflow/run | Measured job time | Main contributor |
| --- | ---: | --- |
| macOS `35526094412` | 51.70 min | universal build/package 49.32 min |
| Windows x64 `35526095831` | 50.53 min | build 46.50 min, cache save 3.02 min |
| Windows ARM64, same run | 27.70 min | build 24.62 min |
| Linux x64, same run | 21.42 min | build 18.97 min |
| Linux ARM64, same run | 20.53 min | build 18.88 min |
| FreeBSD, same run | failed at 15.95 min | missing GPUI queue exports |
| Verified FreeBSD recovery `35508120526` | 40.87 min | VM build/package/smoke 40.28 min |
| Public publisher `35510019484` | 1.87 min | upload and anonymous download verification |
| Public macOS acceptance `35510111144` | 0.58 min | real public DMG install and acceptance |

Current native critical path is approximately 52 minutes before publication, not
including runner queue time. These are different runs, so about 54 minutes total
is a planning estimate, not an observed successful all-platform release duration.

The old automatic policy intentionally batches 30 minutes of quiet and enforces
a default six-hour interval, with an hourly scheduled catch-up. Explicit release
intent now bypasses those scheduling delays without skipping any tests. The
cross-platform publisher polls macOS every 20 seconds instead of 120, preserving
the same three-hour maximum while reducing final synchronization latency by up
to 100 seconds. Do not disable native tests to chase compilation time.

The highest-value reliability fix is preventing recovery cycles. Regular FreeBSD
releases now use the already hash-verified, dependency-only GPUI compatibility
preparation in a fresh Cargo home and verify it again after build. Source selection
uses the exact upstream revision, tolerating the independently pinned Linux fork
without changing it. The real native graphical gate uses short private Unix socket
paths, robust X11 title decoding, an exact Jcode window check, and full lifetime
and process-cleanup checks, as proven in the 0.2.1 recovery.

Potential next optimization: profile the macOS per-architecture compile/link split
and cache hit/miss logs before adding parallel architecture jobs. Windows cache
save consumes about three minutes, but disabling saves may increase the next
release's cold-build cost. Neither speculative change belongs in 0.3.0 without
representative runner measurements and full native acceptance.

## Offline validation

```sh
python3 -m unittest discover -s tests -v
python3 -m unittest discover -s scripts -p test_prepare_freebsd_gpui.py -v
```

`test_freebsd_regular_smoke.py` executes functions extracted from the actual normal
workflow, reusing the recovery regression cases. These tests do not substitute for
a complete native FreeBSD build and graphical smoke in the release workflow.
