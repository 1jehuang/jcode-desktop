# Wayland presentation probe (diagnostics only)

This is a reconstruction of the measured Linux probe, not a change to the shipping renderer, dependency pins, or Desktop timing policy. Run from Bash on a machine with Git, tar and local clones containing these commits:

| Input | Commit | Default clone |
|---|---|---|
| GPUI | `2257af1a5628de64ff3ce385139aeb23e330bf74` | `~/gpui` |
| Desktop | `3f46cf80611d35473974778f8589f07eb07ac8eb` | checkout containing this README |
| jcode (sibling SDK) | `be107994be22c315525275bc65c2d365b357a514` | `~/jcode` |

```bash
# From the Desktop checkout. Optionally set GPUI_REPO, DESKTOP_REPO, JCODE_REPO
# or TMPDIR to existing absolute paths. Choose a private disk with build space.
checkout=$PWD
root=$(scripts/perf-probes/wayland/prepare.sh) || exit 1
cd "$root/jcode-desktop" || exit 1
RUSTUP_TOOLCHAIN=stable cargo metadata --offline --locked --format-version 1 >/dev/null
justrust build --release --locked -p jcode-desktop
cd "$checkout" || exit 1
python3 scripts/perf-suite.py "$root/results" --scenario horizontal --display wayland \
  --retention on --panels 6 --panel-width .5 --transcript long-history \
  --frame-details --seconds 30 --repeats 3 --binary "$root/trace-desktop"
for run in "$root"/results/on-flat-*; do
  python3 scripts/presentation-report.py "$run/horizontal-frames.jsonl" "$run"/presentation-*.tsv || exit 1
done
```

`prepare.sh` creates a fresh mode-0700 directory, reads committed trees with `git archive`, checks then applies each patch there, and prints the root path. The metadata command requires cached dependencies (omit `--offline` to fetch). `engine.patch` instruments the compiled `fast/wayland_client.rs` and Wayland window draw path. `desktop.patch` adds sampler clock calibration and routes **only the archived workspace** and lockfile to the patched sibling `present-engine`. Keep all three directories as siblings. The offline fixture does not send prompts or use a model provider. The launcher enables tracing only inside the private fixture process.

For a native Wayland diagnostic run, set `GPUI_NAV_PRESENTATION_TRACE_DIR="$root/traces"` in the measured process environment and leave `WAYLAND_DEBUG` unset. Use the resulting `target/release/jcode-desktop` with the loaded-navigation runner and enable its detailed frame journal (`frame_details: true` in the profile request). On Linux, detailed samples with an origin include `frame_origin_monotonic_ns: [lo, hi]`. Add a relative frame edge to both bounds to obtain its possible CLOCK_MONOTONIC interval. For an unambiguous correlation, require the whole event to fit inside one candidate interval even at the worst origin bound. Do not treat elapsed renderer draw time as compositor presentation latency.

See [PRESENTATION-TRACE.md](PRESENTATION-TRACE.md) for the exact TSV schema, clock domains, buffered shutdown behavior and successful-submission filter. Preparing or checking metadata does not launch Desktop or exercise a GPU.
