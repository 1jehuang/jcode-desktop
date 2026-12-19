# Desktop 0.8.2 acceptance and follow-ups

## Published build

`desktop-v0.8.2` is `c951dfc`, with runtime `b23fcdcde` and Mac build 149.
It restores recent sidebar conversations, keeps temporary model-access checks
on the chosen model, and brings the Mac session counter back on reconnect.
The fixes below did **not** change that release.

- [Publication](https://github.com/1jehuang/jcode-desktop/actions/runs/50435902605)
  and [public Mac acceptance](https://github.com/1jehuang/jcode-desktop/actions/runs/50436224086)
  succeeded. The website, updater and versioned manifests agreed on all 16
  advertised payload sizes and hashes. Both Sparkle feeds advertised build 149.
- All [47 earlier macOS builds](https://github.com/1jehuang/jcode-desktop/actions/runs/50436226206)
  upgraded and relaunched, including ten using the legacy feed. The initial
  matrix needed a signal fallback for the **old** 0.8.1 and 0.8.2-beta.1 processes.
  A [targeted rerun](https://github.com/1jehuang/jcode-desktop/actions/runs/50440656436)
  used AppKit to quit the GUI by PID for both builds and 0.7.4. All six exits
  before and after installation finished in 165 to 344 ms without a fallback.
  This checks OS quit, not a simulated keyboard shortcut.
- [Linux and Windows x64 and ARM64](https://github.com/1jehuang/jcode-desktop/actions/runs/50436228301)
  passed. A separate Linux 0.8.1 to 0.8.2 in-app update used one Restart click,
  restored the same profile and transcript, and accepted keyboard input.

## Workarounds on 0.8.2

- **Starting session after closing release notes:** before sending a prompt,
  click **+** to open a ready chat. This was verified on the published Linux
  package. If you already queued a prompt, check the queue before resending it.
- **Finder won't reopen Desktop after Quit:** click the session counter, select
  **Quit jcode menu bar**, then reopen Jcode. A [signed-package check](https://github.com/1jehuang/jcode-desktop/actions/runs/50442310487)
  asked AppKit to terminate just the accessory, then verified normal open
  started the GUI and a new counter. It did not simulate a menu click.

## Separate fixes and test boundaries

- `1c336ed` and `2b1fad5`: one actionable warning after retry exhaustion, and
  first-chat startup while release notes have focus. Six Linux GUI runs covered
  fresh and returning profiles against the packaged daemon and a **synthetic**
  loopback provider. Temporary errors recovered on Sol, credential denial did
  not retry, and persistent failures produced one Copy/Resume pair after three
  automatic retries. Copy returned the original 403. Resume retained the session
  and a single copy of the prompt, then accepted typing without another click.
- `622f785`: [the original Mac package](https://github.com/1jehuang/jcode-desktop/actions/runs/50441026077)
  registered the GUI and the accessory under the same bundle ID. Plain `open`
  could return without launching a GUI when only the counter was running. The
  [isolated layout trial](https://github.com/1jehuang/jcode-desktop/actions/runs/50441608317)
  registered the counter separately, passed ZIP and DMG checks, and reopened
  and quit the GUI while the same counter kept its lock. This was an **ad hoc**
  repackage of the published executables, not a newly notarized release. To
  repeat, run `macos-installed-smoke.yml` on the follow-up branch with tag
  `desktop-v0.8.2`, `verify_menubar`, `probe_bundle_quit` and `test_runtime_layout`
  enabled. A future signed package still needs the normal notarization and
  Sparkle upgrade gates, including a test starting from 0.8.2.
- Runtime `c3041e940` separately preserves pins and labels when rebuilding a
  missing local index. It is not the runtime pinned by Desktop 0.8.2.
