import csv
import contextlib
import io
import importlib.util
import random
import tempfile
import sys
from pathlib import Path
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
spec = importlib.util.spec_from_file_location('perf_suite', Path(__file__).with_name('perf-suite.py'))
suite = importlib.util.module_from_spec(spec)
spec.loader.exec_module(suite)


def frame(draws=0, draw_ms=2.0, presents=0, present_ms=16.0):
    return dict(interval_ms=100, draw_count=draws, draw_mean_ms=draw_ms if draws else None,
                draw_p95_ms=draw_ms if draws else None, draw_max_ms=draw_ms if draws else None,
                animation_present_count=presents,
                animation_present_mean_ms=present_ms if presents else None,
                input_p95_ms=None, input_max_ms=None, ui_wake_lag_ms=1)


class PerfSuiteTests(unittest.TestCase):
    def test_pacing_csv_distinguishes_idle_from_a_slow_active_interval(self):
        idle = frame() | dict(unix_ms=1100)
        active = frame(draws=5, presents=4, present_ms=10) | dict(
            unix_ms=1200, animation_present_max_ms=16.7, animation_missed_120hz_slots=1)
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / 'pacing.csv'
            suite.write_pacing_trace(path, [idle, active], 1000)
            with path.open(newline='') as stream:
                rows = list(csv.DictReader(stream))
        self.assertEqual([r['end_ms'] for r in rows], ['100', '200'])
        self.assertEqual([r['active_fps'] for r in rows], ['', '100.0'])
        self.assertEqual(rows[1]['estimated_missed_120hz_slots'], '1')
        self.assertEqual(rows[1]['present_max_ms'], '16.7')

    def test_loaded_gate_is_opt_in_and_horizontal_only(self):
        args = suite.parse_args(['out', '--loaded-navigation-gate'])
        self.assertEqual((args.panels, args.panel_width, args.transcript, args.display, args.retention),
                         (6, .5, 'long-history', 'wayland', 'on'))
        name, = args.scenario
        self.assertNotIn(name, suite.SCENARIOS)
        self.assertNotIn(name, suite.SETUP)
        self.assertEqual([key for key, _ in suite.scenario_keys(name, None)],
                         [suite.FOCUS['right']] * 5 + [suite.FOCUS['left']] * 5)

    def test_loaded_gate_rejects_nominal_fixture_with_one_empty_panel(self):
        row = dict(row=0, panels=[dict(id=i, width=.5, history_items=10_000) for i in range(6)])
        nav = dict(active_row=0, overview=False, rows=[row, dict(row=1, panels=[])])
        self.assertIs(suite.loaded_row(nav), row)
        row['panels'][5]['history_items'] = 0
        with self.assertRaises(RuntimeError):
            suite.loaded_row(nav)

        nav['rows'][1]['panels'].append(row['panels'].pop())
        with self.assertRaises(RuntimeError):
            suite.loaded_row(nav)

    def test_frame_edges_require_diagnostic_run(self):
        self.assertTrue(suite.parse_args(['out', '--scenario', 'horizontal', '--frame-details']).frame_details)
        with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
            suite.parse_args(['out', '--loaded-navigation-gate', '--frame-details'])

    def test_loaded_gate_validates_active_output_and_app_gpu(self):
        gpu = 'desktop graphics: GpuSpecs { is_software_emulated: false,'
        output = dict(active=True, name='HEADLESS-1', current_mode={'refresh': 120000})
        suite.loaded_display([output], gpu)
        with self.assertRaises(RuntimeError):
            suite.loaded_display([output], gpu.replace('false', 'true'))
        output['current_mode']['refresh'] = 60000
        with self.assertRaises(RuntimeError):
            suite.loaded_display([output], gpu)

    def test_loaded_run_fails_on_idle_missing_telemetry_tail_and_motion(self):
        good = dict(animation_fps=120, animation_frames=800, requested_seconds=8, seconds=7.9,
                    animation_p95_max_ms=9, animation_max_ms=11, animation_missed_120hz_slots=0,
                    sampler_count=1, active_capture=True, pan_left=3, pan_right=4, focused_panels=6,
                    actual_left_px=1600, actual_right_px=2000, canvas_width=1500)
        self.assertEqual(suite.loaded_gate_errors(good), [])
        for field, bad in [('animation_fps', None), ('animation_fps', 118), ('animation_frames', 15),
                           ('animation_p95_max_ms', 11), ('animation_max_ms', 17), ('seconds', 1),
                           ('animation_missed_120hz_slots', None), ('animation_missed_120hz_slots', 1),
                           ('active_capture', False), ('sampler_count', 2), ('pan_left', 1),
                           ('pan_right', 1), ('focused_panels', 5), ('actual_left_px', 0)]:
            with self.subTest(field=field, bad=bad):
                self.assertTrue(suite.loaded_gate_errors(good | {field: bad}))

    def test_every_scenario_has_keys_except_idle(self):
        for name in suite.SCENARIOS:
            keys = suite.scenario_keys(name, random.Random(1))
            self.assertEqual(name == 'idle', not keys, name)

    def test_stress_is_reproducible_and_closes_what_it_opens(self):
        a = suite.scenario_keys('stress', random.Random(7))
        self.assertEqual(a, suite.scenario_keys('stress', random.Random(7)))
        opened = sum(chord == suite.NEW for chord, _ in a)
        closed = sum(chord == suite.CLOSE for chord, _ in a)
        self.assertEqual(opened, closed)

    def test_spawn_close_opens_and_closes_the_same_number(self):
        keys = [chord for chord, _ in suite.scenario_keys('spawn-close', random.Random(0))]
        self.assertEqual(keys.count(suite.NEW), keys.count(suite.CLOSE))

    def test_fps_comes_from_presentation_intervals_weighted_by_count(self):
        before = dict(unix_ms=0, main_cpu_ticks=0, main_thread_ticks=0, rss_kb=1024)
        after = dict(unix_ms=1000, main_cpu_ticks=0, main_thread_ticks=0, rss_kb=1024)
        summary = suite.summarize([frame(4, 2.0, 3, 10.0), frame(1, 6.0, 1, 50.0)], before, after)
        self.assertAlmostEqual(summary['animation_fps'], 1000 / 20.0)
        self.assertAlmostEqual(summary['draw_mean_ms'], (4 * 2.0 + 6.0) / 5)

    def test_idle_has_no_fps(self):
        before = dict(unix_ms=0, main_cpu_ticks=0, main_thread_ticks=0, rss_kb=1024)
        after = dict(unix_ms=1000, main_cpu_ticks=0, main_thread_ticks=0, rss_kb=1024)
        self.assertIsNone(suite.summarize([frame()], before, after)['animation_fps'])

    def test_compare_flags_only_real_regressions(self):
        base = {'x': dict(draw_mean_ms=4.0, main_thread_cpu_percent=50.0, animation_fps=60.0)}
        same = {'x': dict(draw_mean_ms=4.2, main_thread_cpu_percent=52.0, animation_fps=58.0)}
        self.assertEqual(suite.compare(same, base, 0.15), [])
        worse = {'x': dict(draw_mean_ms=6.0, main_thread_cpu_percent=50.0, animation_fps=40.0)}
        problems = suite.compare(worse, base, 0.15)
        self.assertEqual(len(problems), 2)
        tiny = {'x': dict(draw_mean_ms=0.5, main_thread_cpu_percent=1.0, animation_fps=60.0)}
        self.assertEqual(suite.compare(tiny, {'x': dict(draw_mean_ms=0.2, main_thread_cpu_percent=0.6)}, 0.15), [])


if __name__ == '__main__':
    unittest.main()
