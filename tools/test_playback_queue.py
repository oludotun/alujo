"""Disposable restart tests. Never open an audio driver or install a login hook."""
import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import playback_queue as q


def reading(mode):
    return dict(final=True, muted=True, rate=48000, duration_s=q.SECONDS,
                frames=q.SECONDS * 48000, shared_event_output=True, requested_frames=128,
                tracks=50, driver="WASAPI " + q.ENDPOINT, cpu_burst_workers=16 if mode == "load" else 0,
                observed_buffers=[480, 480], dropouts=0, gap_frames=0, driver_errors=0,
                underruns=0, missed=0, disk_dropouts=0, callback_allocations=0, dsp_allocations=0)


class RecoveryTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        self.enterContext(patch.object(q, "ROOT", root))
        self.enterContext(patch.object(q, "verify_inputs"))
        self.enterContext(patch.object(q, "ready"))
        self.enterContext(patch.object(q, "soak", self.soak))
        self.enterContext(patch.object(q, "latency", self.latency))
        q.save(root / "plan.json", {"seconds": q.SECONDS})
        self.starts = []

    def soak(self, folder, mode):
        self.starts.append(mode)
        final = reading(mode)
        (folder / "progress.jsonl").write_text(json.dumps(final) + "\n", encoding="utf-8")
        (folder / "exit-code.txt").write_text("2", encoding="ascii")
        return dict(exit=2, final=final, **q.validate_soak(mode, final, 2))

    def fixture(self, mode, size):
        data = []
        for tracks in (8, 50, 8, 50):
            summary = dict(rate=48000, volume=0, tracks=tracks, requested_frames=size,
                           shared_event_output=mode == "shared", max_buffer=size, min_buffer=size,
                           device=("WASAPI exclusive · " if mode == "exclusive" else "") + q.ENDPOINT,
                           dropouts=0, gap_frames=0, missed=0, driver_errors=0, allocations=0, dsp_allocations=0)
            data.append(dict(summary=summary, edits=[
                dict(kind=k, request_to_output_ms=30, dispatch_wait_ms=1, dispatch_to_submit_ms=2)
                for k in ("gain", "mute", "note") * 4]))
        report = dict(edits=48, budget="pass", errors=[])
        return report, data

    def latency(self, folder):
        self.starts.append("latency")
        rows, batches = [], {}
        for mode, size in q.MATRIX:
            report, data = self.fixture(mode, size)
            name = mode + str(size)
            # Include a measured failure to ensure completion remains separate from passing.
            code = 2 if mode == "shared" else 0
            q.save(folder / (name + ".json"), report)
            (folder / (name + ".exit")).write_text(str(code), encoding="ascii")
            (folder / (name + ".jsonl")).write_text(
                "".join(json.dumps(r) + "\n" for r in data), encoding="utf-8")
            batch_rows, batches[name] = q.read_batch(folder, mode, size)
            rows.extend(batch_rows)
        csv, result = q.edit_report(rows, batches)
        (folder / "edits.csv").write_bytes(csv)
        return result

    def test_restarts_at_each_boundary_and_is_idempotent(self):
        for i, mode in enumerate(q.STAGES):
            partial = q.ROOT / (mode + "-001")
            partial.mkdir()
            log = partial / "progress.jsonl"
            log.write_bytes(b'{"final":false}\n{"torn"')
            with patch.object(q, "ready", side_effect=[None, RuntimeError("power loss")]):
                if i < 2:
                    with self.assertRaisesRegex(RuntimeError, "power loss"):
                        q.run_queue()
                else:
                    q.run_queue()
            self.assertEqual(self.starts, list(q.STAGES[:i+1]))
            self.assertEqual(log.read_bytes(), b'{"final":false}\n{"torn"')
            self.assertEqual(q.prefix()[0][mode]["attempt"], mode + "-002")
        q.run_queue()
        self.assertEqual(self.starts, list(q.STAGES))
        result = q.read(q.ROOT / "status.json")
        self.assertEqual(result["stage"], "complete")
        self.assertFalse(result["latency_passed"])
        self.assertFalse(result["period128"])

    def test_orphan_result_cannot_trigger_a_new_trial(self):
        q.run_queue()
        (q.ROOT / "idle-001/complete.json").unlink()
        with self.assertRaisesRegex(RuntimeError, "Orphaned"):
            q.run_queue()
        self.assertEqual(self.starts, list(q.STAGES))

    def test_changed_predecessor_blocks_next_handoff(self):
        def substitute(folder, mode):
            result = self.soak(folder, mode)
            if mode == "load":
                (q.ROOT / "idle-001/progress.jsonl").write_text("changed")
            return result
        with patch.object(q, "soak", substitute), self.assertRaisesRegex(RuntimeError, "Evidence"):
            q.run_queue()
        self.assertEqual(self.starts, ["idle", "load"])
        self.assertFalse((q.ROOT / "load-001/complete.json").exists())

    def test_modified_verdict_or_csv_cannot_pass(self):
        q.run_queue()
        for mode, key in (("idle", "continuity"), ("latency", "passed")):
            path = q.ROOT / (mode + "-001") / "complete.json"
            result = q.read(path)
            q.save(path, dict(result, **{key: not result[key]}))
            with self.assertRaisesRegex(RuntimeError, "Wrong"):
                q.run_queue()
            q.save(path, result)
        folder = q.ROOT / "latency-001"
        (folder / "edits.csv").write_bytes(b"stub")
        q.save(path, dict(result, files=q.evidence(folder)))
        with self.assertRaisesRegex(RuntimeError, "CSV"):
            q.run_queue()

    def test_status_reader_does_not_block_completion(self):
        save = q.save
        def held(path, data):
            if path.name == "status.json":
                raise PermissionError("viewer")
            save(path, data)
        with patch.object(q, "save", held):
            q.run_queue()
        self.assertEqual(list(q.prefix()[0]), list(q.STAGES))

    def test_changed_log_blocks_handoff(self):
        q.attempt("idle")
        (q.ROOT / "idle-001/progress.jsonl").write_bytes(b"changed")
        with self.assertRaisesRegex(RuntimeError, "Evidence changed"):
            q.run_queue()
        self.assertEqual(self.starts, ["idle"])

    def test_incomplete_or_wrong_condition(self):
        for invalid in (dict(final=False), dict(muted=False), dict(duration_s=28799),
                        dict(frames=100), dict(shared_event_output=False), dict(cpu_burst_workers=0)):
            with self.assertRaises(RuntimeError):
                q.validate_soak("load", dict(reading("load"), **invalid), 0)
        measured = q.validate_soak("idle", dict(reading("idle"), dropouts=3), 101)
        self.assertFalse(measured["continuity"])

    def test_score_all_192_and_reject_exactly_50_ms(self):
        total = 0
        for mode, size in q.MATRIX:
            report, data = self.fixture(mode, size)
            rows, verdict = q.score(mode, size, 0, report, data)
            self.assertTrue(verdict["passed"])
            total += len(rows)
            data[0]["edits"][0]["request_to_output_ms"] = 50
            self.assertFalse(q.score(mode, size, 0, report, data)[1]["passed"])
        self.assertEqual(total, 192)

    @unittest.skipUnless(os.name == "nt", "Windows lock")
    def test_single_owner_and_release(self):
        with q.ownership() as first, q.ownership() as second:
            self.assertTrue(first)
            self.assertFalse(second)
        with q.ownership() as again:
            self.assertTrue(again)


if __name__ == "__main__":
    unittest.main()
