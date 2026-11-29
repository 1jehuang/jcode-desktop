#!/usr/bin/env python3
"""Join compositor feedback to the app present call containing its request and submit.

Usage: presentation-report.py horizontal-frames.jsonl presentation-PID-0.tsv
The measured fixture must use one application window and one private output.
Never compare instrumented timing directly to a normal navigation gate.
"""
import argparse
import bisect
from collections import Counter
import json
import math
from pathlib import Path
import re

FIELD_COUNTS = {'clock': 2, 'request': 3, 'skipped': 3, 'submitted': 3, 'failed': 3,
                'output': 4, 'presented': 8, 'discarded': 3}
LATE_NS = 10_000_000  # Same threshold as the loaded gate's worst-window p95.


def complete_records(data):
    # SIGTERM can interrupt the fixture's buffered writer mid-record. Only
    # discard the unterminated suffix, never recover past a malformed row.
    *lines, suffix = data.split(b'\n')
    return (line.decode('ascii') for line in lines), len(suffix)


def read_trace(lines):
    records, clocks = {}, set()
    for line in lines:
        kind, *fields = line.split()
        if kind == 'unavailable':
            raise ValueError('compositor presentation protocol unavailable')
        if len(fields) != FIELD_COUNTS.get(kind):
            raise ValueError(f'invalid {kind} record')
        values = [int(s) for s in fields]
        if kind == 'clock':
            clocks.add(values[0])
            continue
        number, surface, timestamp, *extra = values
        if kind in ('request', 'skipped'):
            if number in records:
                raise ValueError('duplicate request')
            records[number] = dict(surface=surface, request=timestamp, outputs=set(), skipped=kind == 'skipped')
            continue
        record = records[number]
        if record['surface'] != surface:
            raise ValueError('surface changed for request')
        if kind == 'output':
            record['outputs'].add(extra[0])
        elif kind in ('submitted', 'failed'):
            if 'finish' in record:
                raise ValueError('duplicate submit marker')
            record.update(finish=timestamp, submitted=kind == 'submitted')
        elif kind in ('presented', 'discarded'):
            if 'outcome' in record:
                raise ValueError('duplicate terminal feedback')
            record['outcome'] = kind
            if kind == 'presented':
                sec, nsec, seq, refresh, flags = extra
                if not 0 <= nsec < 10**9:
                    raise ValueError('invalid presentation timestamp')
                record.update(shown_ns=sec * 10**9 + nsec, seq=seq, refresh=refresh, flags=flags)
        else:
            raise ValueError(f'unknown event {kind}')
    return records, clocks


def summarize(samples, records, clocks):
    if len(clocks) != 1:
        raise ValueError('missing or ambiguous compositor clock')
    keys = {(s['pid'], s['window'], s['sampler_id'], s['capture_id']) for s in samples}
    if len(keys) != 1 or len({r['surface'] for r in records.values()}) != 1:
        raise ValueError('expected one window, sampler, capture and surface')
    records = sorted(records.values(), key=lambda r: r['request'])
    starts = [r['request'] for r in records]
    counts, flags, refresh, outputs = Counter(), Counter(), Counter(), set()
    intervals, seq_steps, window_p95 = [], [], []
    previous_end = previous_shown = previous_shown_end = None
    paired = Counter()
    worst = None
    for sample in samples:
        window = []
        edges = sample.get('frame_edges_ns')
        if edges is None:
            previous_end = previous_shown = None
            continue
        if edges and not sample.get('frame_origin_monotonic_ns'):
            raise ValueError('missing monotonic clock calibration')
        for frame in edges:
            if frame is None:
                previous_end = previous_shown = None
                continue
            (draw, drawn, begin, end), active = frame
            if not draw <= drawn <= begin <= end:
                raise ValueError('out-of-order frame edges')
            prior_end = previous_end
            lo, hi = sample['frame_origin_monotonic_ns']
            if lo > hi:
                raise ValueError('invalid monotonic bounds')
            # Insist the entire request/submit span fits for *every* possible origin.
            i = bisect.bisect_left(starts, begin + hi)
            hits = records[i:bisect.bisect_right(starts, end + lo)]
            counts['frames'] += 1
            if active is not None:
                counts['active_frames'] += 1
            if active is None or previous_end is None or end - previous_end != active:
                previous_shown = None
            previous_end = end
            if len(hits) != 1 or not hits[0].get('submitted') or not (hits[0]['request'] <= hits[0]['finish'] <= end + lo):
                counts['unmatched'] += 1
                if active is not None:
                    counts['active_unmatched'] += 1
                previous_shown = None
                continue
            r = hits[0]
            counts['matched'] += 1
            outcome = r.get('outcome', 'pending')
            if active is not None:
                counts['active_' + outcome] += 1
            if outcome != 'presented':
                if outcome != 'discarded':
                    previous_shown = None
                continue
            flags[r['flags']] += 1
            refresh[r['refresh']] += 1
            outputs.update(r['outputs'])
            if previous_shown is not None:
                delta = r['shown_ns'] - previous_shown['shown_ns']
                if delta <= 0:
                    raise ValueError('non-increasing compositor timestamp')
                intervals.append(delta)
                window.append(delta)
                # Ignore bridged discards here: one app interval cannot be
                # compared to a compositor span covering multiple submissions.
                if prior_end == previous_shown_end:
                    if delta > LATE_NS:
                        side = 'both_late' if active > LATE_NS else 'only_compositor_late'
                    else:
                        side = 'only_app_late' if active > LATE_NS else 'neither_late'
                    paired[side] += 1
                    if worst is None or delta > worst['shown_ns']:
                        worst = dict(shown_ns=delta, app_interval_ns=active, draw_ns=drawn-draw,
                                     present_call_ns=end-begin, outside_ns=active-(drawn-draw)-(end-begin))
                if r['seq'] and previous_shown['seq']:
                    step = r['seq'] - previous_shown['seq']
                    if step <= 0:
                        raise ValueError('non-increasing compositor sequence')
                    seq_steps.append(step)
            previous_shown = r
            previous_shown_end = end
        if window:
            window_p95.append(sorted(window)[math.ceil(len(window)*.95)-1])
    if len(outputs) > 1:
        raise ValueError('multiple outputs, no single-output cadence')
    if not intervals:
        raise ValueError(f'no consecutive active presentations: {counts}')
    ordered = sorted(intervals)
    return dict(counts=counts, compositor_clock_id=next(iter(clocks)), output_ids=sorted(outputs),
                presentation_flags=flags, reported_refresh_ns=refresh, shown_intervals=len(intervals),
                shown_active_fps=len(intervals)*1e9/sum(intervals), shown_p95_ms=ordered[math.ceil(len(ordered)*.95)-1]/1e6,
                shown_max_ms=max(intervals)/1e6, worst_window_p95_ms=max(window_p95)/1e6,
                active_feedback_coverage=(counts['active_presented']+counts['active_discarded'])/counts['active_frames'],
                paired_intervals_at_10_ms=paired, worst_directly_paired=worst,
                shown_intervals_gt_12_5_ms=sum(v>12_500_000 for v in intervals),
                intervals_with_sequence=len(seq_steps), missed_sequence_slots=sum(s-1 for s in seq_steps) if seq_steps else None)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('frames', type=Path)
    p.add_argument('trace', type=Path)
    p.add_argument('--min-coverage', type=float, default=.95,
                   help='minimum active terminal-feedback fraction for a usable diagnostic (default .95)')
    args = p.parse_args()
    if not 0 < args.min_coverage <= 1:
        p.error('--min-coverage must be in (0, 1]')
    samples = [json.loads(line) for line in args.frames.read_text().splitlines()]
    match = re.fullmatch(r'presentation-(\d+)-\d+\.tsv', args.trace.name)
    if not match or {s['pid'] for s in samples} != {int(match[1])}:
        p.error('feedback file PID does not match measured app PID')
    lines, tail = complete_records(args.trace.read_bytes())
    result = summarize(samples, *read_trace(lines))
    result['incomplete_tail_bytes'] = tail
    print(json.dumps(result, indent=2))
    if result['active_feedback_coverage'] < args.min_coverage:
        p.exit(1, 'Incomplete compositor feedback coverage. Do not infer smoothness from this sample.\n')


if __name__ == '__main__':
    main()
