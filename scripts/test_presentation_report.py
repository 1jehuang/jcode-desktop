import runpy
import unittest
from pathlib import Path

m = runpy.run_path(str(Path(__file__).with_name('presentation-report.py')))


class PresentationTests(unittest.TestCase):
    def fixture(self):
        edges, lines = [], ['clock 1 900']
        for i in range(5):
            end = i*100+20
            edges.append(([end-20, end-15, end-12, end], None if i in (0, 3) else 100))
            t = 1000+end-8
            lines.extend([f'request {i} 7 {t}', f'submitted {i} 7 {t+3}'])
            lines.append(f'discarded {i} 7 {t+30}' if i==1 else f'presented {i} 7 {t+30} 2 {i*10_000_000} {100+i} 8333333 1')
        return [dict(pid=1, capture_id='a', sampler_id='s', window='w', frame_edges_ns=edges, frame_origin_monotonic_ns=[999,1001])], lines

    def test_discarded_bridge_but_idle_breaks(self):
        samples, lines = self.fixture()
        r = m['summarize'](samples,*m['read_trace'](lines))
        self.assertEqual((r['shown_intervals'],r['missed_sequence_slots'],r['counts']['active_discarded']), (2,1,1))
        self.assertEqual(r['shown_max_ms'],20)

    def test_missing_feedback_is_not_discarded(self):
        samples, lines = self.fixture()
        lines = [line for line in lines if not line.startswith('discarded')]
        r = m['summarize'](samples,*m['read_trace'](lines))
        self.assertEqual((r['counts']['active_pending'],r['counts']['active_discarded'],r['shown_intervals']), (1,0,1))

    def test_zero_sequence_is_unknown(self):
        samples, lines = self.fixture()
        records, clocks = m['read_trace'](lines)
        for rec in records.values():
            rec['seq']=0
        self.assertIsNone(m['summarize'](samples,records,clocks)['missed_sequence_slots'])

    def test_unmatched_is_not_counted(self):
        samples, lines = self.fixture()
        records, clocks = m['read_trace'](lines)
        records[1]['finish'] += 1000
        self.assertEqual(m['summarize'](samples,records,clocks)['counts']['unmatched'],1)

    def test_only_unterminated_suffix_is_discarded(self):
        lines, trailing = m['complete_records'](b'clock 1 100\nsubmitted 1 7\npre')
        self.assertEqual(trailing, 3)
        with self.assertRaisesRegex(ValueError, 'invalid submitted record'):
            m['read_trace'](lines)
        lines, trailing = m['complete_records'](b'clock 1 100\n')
        self.assertEqual((list(lines), trailing), (['clock 1 100'], 0))

    def test_paired_late_counts_exclude_discard_bridges(self):
        samples, lines = self.fixture()
        records, clocks = m['read_trace'](lines)
        records[4]['shown_ns'] += 2_000_000
        r = m['summarize'](samples,records,clocks)
        self.assertEqual(r['paired_intervals_at_10_ms'], {'only_compositor_late': 1})
        self.assertEqual(r['worst_directly_paired']['shown_ns'], 12_000_000)
        self.assertEqual(r['worst_window_p95_ms'], 20)
        self.assertEqual(r['active_feedback_coverage'], 1)
