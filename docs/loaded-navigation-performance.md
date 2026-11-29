# Loaded horizontal navigation at 120 Hz

Run `python3 scripts/perf-suite.py target/perf/loaded-120 --loaded-navigation-gate --seconds 10 --repeats 3` from the Desktop checkout with a current release binary. The destination must be new. This runs the real application, not a simulated render loop. Each repeat creates a fresh private Wayland compositor and an offline workspace. It verifies a hardware renderer, a 120 Hz output and six half-width panels in one strip, each containing 10,000 actual transcript items. It presses the native focus shortcuts five times right and five times left repeatedly, and checks focus and camera movement in both directions.

## What the numbers mean

`animation_fps` counts GPUI present-call intervals during active animation, excluding idle gaps. It is not physical scanout FPS; on a 120 Hz output it can exceed 120. `draw_mean_ms` measures drawing work, not the whole display interval. A 120 Hz refresh interval is 8.33 ms. The gate checks each repeat separately: at least 119 animation FPS to allow measurement jitter, no estimated missed refresh slots, worst interval no longer than 12.5 ms, worst sample-window p95 at most 10 ms, and sufficient input, motion and sampling coverage. The gate returns nonzero on a miss but writes individual results in `runs.json` first. Each repeat's `pacing.csv` shows active FPS, draw time, worst interval and estimated missed slots by time from the start of measurement. Blank active FPS means no animation intervals in that window. Missed slots are estimated by rounding each histogram interval to the nearest number of 120 Hz refresh periods, not read from a physical display counter.

## Measured November 28, 2026

Intel Arc B390, private Sway output at 2880×1800 / 120 Hz, scale 1.6, release builds using the same pinned SDK. The comparisons used identical instrumentation and the same six-panel fixture. Each row shows three fresh ten-second runs. No CPU profiler was attached to the timings below.

| Build | Active FPS, each run | Mean draw time¹ | Estimated missed slots, each run | Worst interval |
| --- | --- | ---: | --- | ---: |
| Before | 102.6 / 104.0 / 111.8 | 7.76 ms | 71 / 69 / 34 | 33.47 ms |
| Indexed prompt ranks, no per-row visibility canvas | 119.4 / 122.1 / 120.4 | 4.86 ms | 42 / 14 / 29 | 20.32 ms |
| Also paint inline code in the selection canvas | 122.0 / 121.9 / 123.6 | 4.72 ms | 11 / 11 / 6 | 16.92 ms |

¹ Median of the three run means. The last build averaged roughly a 120 Hz presentation cadence but **did not pass the seamlessness gate**. A diagnostic with six empty panels, not a substitute for loaded acceptance, measured 2.02 ms mean draw time and 0 / 1 / 1 estimated missed slots. That control shows some scheduling jitter exists even without transcript rendering.

A longer 30-second run of the combined build delivered 147 shortcuts, focused all six panels and recorded 2,780 active presentation intervals. It averaged 120.5 FPS and 4.69 ms per draw, but had 91 estimated missed refresh slots and a worst interval of 21.64 ms. This is why a short-run mean near 120 is not a seamlessness claim.

The final integrated build (`f4d3503`, GPUI `2257af1`) also defers keyboard tab ordering until navigation needs it and locates the sticky prompt from the viewport. In the same 30-second trace it focused all six panels, delivered 147 shortcuts, and recorded **125.7 active FPS, 3.82 ms mean draw time, 11 estimated missed refresh slots across 2,906 active intervals, and a 16.65 ms worst interval**. The seamlessness gate still failed. The release workspace suite reported 1,983 passing and two failures: the removed hover-tooltip assertion and existing-history title restoration. All 18 focused prompt tests passed.

To investigate without conflating profiler overhead with frame times, run `python3 scripts/perf-suite.py target/perf/loaded-stacks --scenario horizontal --panels 6 --panel-width .5 --transcript long-history --display wayland --retention on --cpu-stacks --cpu-frequency 500 --seconds 10 --repeats 1`. In the optimized profile, the old full-transcript prompt lookup no longer dominated. Remaining work includes list layout, GPUI paint, and rendering the scene on the GPU.

### Find out why an active frame missed

```sh
python3 scripts/perf-suite.py target/perf/edges --scenario horizontal --panels 6 \
  --panel-width .5 --transcript long-history --display wayland --retention on \
  --frame-details --seconds 30 --repeats 1
python3 scripts/long-frame-report.py target/perf/edges/on-flat-0/horizontal-frames.jsonl \
  --active-only --hz 120 --min-ms 12.5
```

For an active interval, `outside_work_us + current_draw_us + current_present_us` reconstructs the time between consecutive present **ends**. This is app-side timing. A long present call alone does not establish a GPU stall. Collection is opt-in and the acceptance gate rejects it. In one 30-second diagnostic of the six populated panels, 129 of 2,693 active intervals crossed the missed-slot threshold. Draw was the largest component in 120, the present call in six, and time outside both in three. The median draw on those 129 intervals was 11.13 ms. Do not compare those instrumented totals against unprofiled FPS.

Changing the animation fallback to a 16 ms watchdog did not help: median active throughput fell to 113.8 FPS over three 15-second runs. That experiment was not shipped.

Three further 30-second repeats used `3f46cf8` as the control. An experimental renderer shared Markdown strings and moved the fitted prompt fill into the selection canvas. Although 55 focused tests passed, it did not improve the loaded navigation gate and was withdrawn. The rows below report all runs, in order, not the best one.

| Build | Active FPS | Mean draw (ms) | Estimated missed slots | Worst interval (ms) |
| --- | --- | --- | --- | --- |
| Control | 121.2 / 122.1 / 124.5 | 4.10 / 3.99 / 3.82 | 74 / 60 / 5 | 20.97 / 37.85 / 16.97 |
| Experimental | 118.6 / 118.8 / 121.5 | 4.52 / 4.52 / 4.09 | 126 / 106 / 74 | 18.20 / 17.73 / 16.45 |

A separate engine candidate (`eac4f8a`) cached glyph raster bounds per window without retaining atlas tiles. With the same Desktop source and workload, it measured **120.7 / 116.3 / 126.2 active FPS**, **82 / 118 / 2 estimated missed slots**, and worst intervals of **22.76 / 31.95 / 24.40 ms**. None passed, so Desktop did not adopt the engine pin.

A fixture-only allocator trial also illustrated why the gate has two tail checks: one 30-second run had zero estimated missed slots but a worst-window p95 of 12.47 ms, above the 10 ms limit. Its other two runs missed 76 and 57 slots. No production allocator change was made.

An isolated list-layout candidate retained the measurement tree when row dimensions did not change. All 32 focused GPUI list tests passed, including translation and sparse height changes. Candidate and control ran three fresh 30-second sessions each, interleaved in candidate/control, control/candidate, candidate/control order. Both recorded zero estimated missed slots in every run. Candidate worst-window p95 was 11.94 / 11.32 / 12.15 ms versus 11.08 / 12.19 / 11.46 ms for the control. Neither met the 10 ms threshold. The candidate did not show a repeatable advantage and was not shipped.

### Did the compositor actually show those frames?

We ran three fresh 30-second captures of six populated panels on the same private 120 Hz Wayland output, then three with only the transcripts removed. The diagnostic build requested `wp_presentation` feedback on the actual surface commits. These numbers count compositor-reported presentations during animation, not calls to the renderer. Each column lists the repeats in order.

| Fixture | Shown FPS | Overall p95 (ms) | Worst shown interval (ms) | Active frames with terminal feedback |
| --- | --- | --- | --- | --- |
| 6 × 10,000 messages | 122.55 / 122.36 / 122.40 | 8.27 / 8.30 / 8.29 | 14.31 / 11.62 / 10.55 | 98.5% / 98.8% / 99.3% |
| 6 empty panels | 122.49 / 122.61 / 122.50 | 8.30 / 8.29 / 8.30 | 11.43 / 10.54 / 10.35 | 96.1% / 96.4% / 96.4% |

Of 8,809 directly paired loaded intervals, 93 exceeded 10 ms **only on the app clock**, five **only on the compositor clock**, and none on both. On the slowest shown interval (14.31 ms) the app spent 1.93 ms drawing and finished its present call 8.89 ms after the previous one. This does not locate the cause of that pause, but these traces do not support attributing it to a 14 ms transcript draw. Removing the transcript also did not eliminate the occasional interval over 10 ms.

The hardware renderer drove a **virtual** output. It supplied no refresh sequence, refresh interval or hardware-clock flags, so these timestamps cannot prove zero missed refreshes on a physical monitor. Missing evidence at the end of a capture is neither a presentation nor a discard. **Sustained throughput exceeded 120; the seamlessness target is not verified.** The ordinary acceptance gate is unchanged. For a dedicated physical-display test, the same protocol can distinguish supported hardware-timed feedback from app-side estimates. [Reproduce the compositor diagnostic](../scripts/perf-probes/wayland/README.md).
