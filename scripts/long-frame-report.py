#!/usr/bin/env python3
"""Read a frame_details-enabled live-profile JSONL and print one CSV row per frame pair.

The present-start interval contains the previous platform present call, the
current draw, and the two intervening gaps. Gaps include any unobserved CPU or
platform work and idle time. Present-call time is not GPU or scanout time.
"""
import argparse
import csv
import json
import sys
from pathlib import Path


FIELDS = ('capture', 'pid', 'window', 'sampler', 'present_start_us',
          'present_start_interval_us', 'draw_start_interval_us', 'prev_present_us',
          'current_draw_us', 'gap_after_prev_present_us', 'gap_before_present_us',
          'outside_work_us', 'current_present_us', 'present_end_interval_us',
          'animation_interval_us', 'animation_over_budget', 'animation_missed_slots')


def rows(samples, hz=120):
    previous = {}
    for sample in samples:
        key = tuple(sample[k] for k in ('capture_id', 'pid', 'window', 'sampler_id'))
        edges = sample.get('frame_edges_ns')
        if edges is None:
            previous.pop(key, None)
            continue
        for frame in edges:
            if frame is None:
                previous.pop(key, None)
                continue
            edges_ns, animation = frame
            draw, drawn, present, end = edges_ns
            if not draw <= drawn <= present <= end:
                raise ValueError('out-of-order GPUI frame edges')
            prev = previous.get(key)
            previous[key] = edges_ns
            if prev is None:
                continue
            pd, _, pp, pe = prev
            if pe > draw:
                raise ValueError('overlapping GPUI frame pairs')
            gap1, gap2 = draw - pe, present - drawn
            if animation is not None and animation != end - pe:
                raise ValueError('GPUI animation interval does not match this pair of present ends')
            times = (present, present - pp, draw - pd, pe - pp, drawn - draw,
                     gap1, gap2, gap1 + gap2, end - present, end - pe)
            active = (None, None, None) if animation is None else (
                animation / 1000, animation * hz > 1_000_000_000,
                max(0, (animation * hz + 500_000_000) // 1_000_000_000 - 1))
            yield (*key, *(t / 1000 for t in times), *active)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('jsonl', type=Path)
    parser.add_argument('--min-ms', type=float, default=0, help='minimum present-start interval')
    parser.add_argument('--active-only', action='store_true', help='only GPUI animation intervals; apply --min-ms to present-end cadence')
    parser.add_argument('--hz', type=int, default=120, help='animation budget refresh rate (default: 120 Hz)')
    args = parser.parse_args()
    if args.hz <= 0:
        parser.error('--hz must be positive')
    writer = csv.writer(sys.stdout)
    writer.writerow(FIELDS)
    observed = False
    with args.jsonl.open() as stream:
        for row in rows(map(json.loads, stream), args.hz):
            observed = True
            interval = row[-3] if args.active_only else row[5]
            if interval is not None and interval >= args.min_ms * 1000:
                writer.writerow(row)
    if not observed:
        parser.exit(1, 'No consecutive detailed frames. Enable frame_details during measurement.\n')


if __name__ == '__main__':
    main()
