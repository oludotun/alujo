"""Regression checks for the muted desktop latency trial. No audio is opened."""
import io
import json
import unittest
from types import SimpleNamespace
from unittest.mock import patch

from check_live_edits import budget, describe_ms, exercise


class TimingTests(unittest.TestCase):
    def setUp(self):
        self.report = dict(dropouts=0, gap_frames=0, allocations=0, dsp_allocations=0,
                           request_to_output_ms=describe_ms([49.999, 22, 23]))

    def test_budget_uses_worst_edit_and_strict_limit(self):
        self.assertEqual(budget(self.report, 3), "pass")
        times = describe_ms([50.0] + list(range(1, 20)))
        self.assertEqual(times["p95"], 19)
        self.assertEqual(times["below_50"], 19)
        self.report["request_to_output_ms"] = times
        self.assertEqual(budget(self.report, 20), "over-budget")

    @patch("check_live_edits.time.sleep")
    def test_idle_cannot_pass_on_interactive_queue(self, _sleep):
        project = dict(clips={"a": dict(track="t")}, tracks={"t": dict(kind="instrument")})
        state = dict(volume=0, allocations=0, playing=True, applied_revision=1, driver_open=True,
                     gap_frames=0, dropouts=0, incidents=[], render_overruns=0, generation=1,
                     sustained_reserve=False, frames=480)
        responses = [{}, {}, dict(project=project, revision=1), dict(status=state),
                     {}, {}, dict(status=dict(state, frames=0)), dict(status=state),
                     dict(status=state), dict(status=state)]
        replies = "".join(json.dumps(dict(result=r)) + "\n" for r in responses)
        client = SimpleNamespace(stdin=io.StringIO(), stdout=io.StringIO(replies))
        with self.assertRaisesRegex(RuntimeError, "idle reserve"):
            exercise(client, None, 128, 3, idle=3)
        self.assertNotIn('"method": "apply"',client.stdin.getvalue())

    def test_absent_measurements_never_pass(self):
        self.assertEqual(budget(self.report, 4), "incomplete")
        del self.report["request_to_output_ms"]
        self.assertEqual(budget(self.report, 3), "incomplete")

    def test_interruption_disqualifies_fast_edits(self):
        for key in ("dropouts", "gap_frames", "allocations", "dsp_allocations", "missed", "driver_errors"):
            with self.subTest(key=key):
                self.assertEqual(budget({**self.report, key: 1}, 3), "interrupted")

    @patch("check_live_edits.time.sleep")
    def test_fallback_cannot_qualify_as_exclusive(self, _sleep):
        endpoint = "WASAPI exclusive · Speakers"
        project = dict(clips={"a": dict(track="t")}, tracks={"t": dict(kind="instrument")})
        state = dict(volume=0, allocations=0, devices=[endpoint], choice=endpoint,
                     requested_frames=128)
        responses = [{}, {}, dict(project=project, revision=1), dict(status=state),
                     {}, dict(status=state), {}, {},
                     dict(status=dict(**state, playing=True, applied_revision=1, driver_open=True,
                                      frames=480, device="System default"))]
        replies = "".join(json.dumps(dict(result=r)) + "\n" for r in responses)
        client = SimpleNamespace(stdin=io.StringIO(), stdout=io.StringIO(replies))
        with self.assertRaisesRegex(RuntimeError, "Unexpected audio driver"):
            exercise(client, endpoint, 128, 3)

    @patch("check_live_edits.time.sleep")
    def test_startup_timeout_does_not_apply_edits(self, _sleep):
        project = dict(clips={"a": dict(track="t")}, tracks={"t": dict(kind="instrument")})
        state = dict(volume=0, allocations=0, playing=True, applied_revision=1, frames=0)
        responses = [{}, {}, dict(project=project, revision=1), dict(status=state),
                     {}, {}] + [dict(status=state)] * 80
        replies = "".join(json.dumps(dict(result=r)) + "\n" for r in responses)
        client = SimpleNamespace(stdin=io.StringIO(), stdout=io.StringIO(replies))
        with self.assertRaisesRegex(RuntimeError, "Playback did not start"):
            exercise(client, None, 128, 3)
        self.assertNotIn('"method": "apply"', client.stdin.getvalue())


if __name__ == "__main__":
    unittest.main()
