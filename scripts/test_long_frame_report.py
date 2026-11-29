import runpy
import unittest
from pathlib import Path

report = runpy.run_path(str(Path(__file__).with_name('long-frame-report.py')))


def sample(edges, sampler='one'):
    return dict(capture_id='cap', pid=1, window='w', sampler_id=sampler, frame_edges_ns=None if edges is None else [
                    None if e is None else ([k * 1000 for k in e[:4]],
                                             e[4] * 1000 if len(e) == 5 else None) for e in edges])


class FrameReportTests(unittest.TestCase):
    def test_partition_across_drain_ignores_other_sampler(self):
        row, = report['rows']([sample([[0, 3, 4, 9]]), sample([[75, 76, 77, 78]], 'two'),
                               sample([]), sample([[15, 20, 22, 25]])])
        fields = dict(zip(report['FIELDS'], row))
        self.assertEqual(row[5:14], (18, 15, 5, 5, 6, 2, 8, 3, 16))
        self.assertEqual(fields['present_start_interval_us'], sum(fields[k] for k in
                         ('prev_present_us', 'current_draw_us', 'outside_work_us')))

    def test_discontinuity_and_disabled_batch_break_pairs(self):
        f = [0, 1, 2, 3]
        self.assertEqual(list(report['rows']([sample([f, None, f]), sample(None), sample([f])])), [])

    def test_budget_only_for_exact_animation_pair(self):
        rows = list(report['rows']([sample([[0, 1, 2, 3], [30000, 30001, 30002, 30003],
                                            [49000, 49001, 49002, 50003, 20000]])]))
        self.assertEqual(rows[0][-3:], (None, None, None))
        self.assertEqual(rows[1][-3:], (20000, True, 1))
        with self.assertRaisesRegex(ValueError, 'does not match'):
            list(report['rows']([sample([[0, 1, 2, 3], [5, 6, 7, 9, 5]])]))
