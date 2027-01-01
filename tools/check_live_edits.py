"""Run a muted edit trial through the desktop engine and a real journal.

Example after building alujo-desktop with --features rt-audit
    python tools/check_live_edits.py desktop/target/release/alujo-desktop.exe SONG [SONG ...]
Use local projects with an instrument clip. Each run operates on a temporary copy.
"""
import argparse
import json
import math
import shutil
import statistics
import subprocess
from agent_fixture import agent_env
import tempfile
import time
from pathlib import Path


def describe_ms(values):
    ordered = sorted(values)
    return dict(median=statistics.median(values), maximum=ordered[-1],
                p95=ordered[math.ceil(0.95 * len(ordered)) - 1],
                below_50=sum(v < 50 for v in values), count=len(values))


def budget(report, edits):
    times = report.get("request_to_output_ms", {})
    if times.get("count") != edits:
        return "incomplete"
    if any(report[k] for k in ("dropouts", "gap_frames", "allocations", "dsp_allocations")) or any(
            report.get(k) for k in ("missed", "driver_errors")):
        return "interrupted"
    return "pass" if times["maximum"] < 50 else "over-budget"


TIMINGS = ("request_to_output_ms", "estimated_output_ms", "callback_ms", "journal_ms",
           "before_submit_ms", "dispatch_wait_ms", "dispatch_to_submit_ms")


def edit_timing(state):
    estimate = state["estimated_output_us"]
    before_submit = state["before_submit_us"]
    wait = state.get("dispatch_wait_us")
    # The client RPC timer overlaps the server clock. Add only disjoint
    # spans, from server receipt to submission, then submission to output.
    total = ((before_submit + estimate) / 1000 + state["graph_ms"]
             if estimate and before_submit is not None else None)
    return dict(swap_ms=state["edit_us"]/1000,
                dispatch_wait_ms=wait/1000 if wait is not None else None,
                dispatch_to_submit_ms=(before_submit-wait)/1000
                if wait is not None and before_submit is not None else None,
                before_submit_ms=before_submit/1000 if before_submit is not None else None,
                request_to_output_ms=total,
                callback_ms=state["edit_callback_us"]/1000,
                estimated_output_ms=estimate/1000 if estimate else None)


def exercise(client, endpoint, frames, edits, idle=0):
    def request(method, **params):
        line = json.dumps(dict(method=method, params=params))
        print(line, file=client.stdin, flush=True)
        reply = client.stdout.readline()
        if not reply:
            raise RuntimeError("Lost engine connection")
        message = json.loads(reply)
        if "error" in message:
            raise RuntimeError(message["error"])
        return message["result"]

    request("transport", op="disconnect_grace", seconds=0)
    request("transport", op="volume", value=0.0)
    sub = request("subscribe")
    revision = sub["revision"]
    project = sub["project"]
    clip = next(c for c in project["clips"].values()
                if project["tracks"][c["track"]]["kind"] in ("instrument", "midi"))
    track = project["tracks"][clip["track"]]

    def status():
        return request("sync", revision=revision, meter_ring=2)["status"]

    for _ in range(80):
        state = status()
        if state.get("volume") == 0 and state.get("allocations") is not None:
            break
        time.sleep(0.05)
    else:
        raise RuntimeError("Cannot confirm mute and rt-audit. Playback cancelled.")
    if endpoint:
        if endpoint not in state["devices"]:
            raise RuntimeError(f"Exclusive endpoint unavailable: {endpoint}")
        request("transport", op="device", name=endpoint, frames=frames)
        for _ in range(80):
            state = status()
            if state.get("choice") == endpoint and state.get("requested_frames") == frames:
                break
            time.sleep(0.05)
        else:
            raise RuntimeError("Exclusive selection was not acknowledged")
    if state["volume"] != 0:
        raise RuntimeError("Output gain changed before playback")

    def verify(state):
        if state["volume"] != 0 or state.get("error") or not state["driver_open"]:
            raise RuntimeError(state.get("error") or "Lost muted audio stream")
        if endpoint and (state["device"] != endpoint or state["choice"] != endpoint):
            raise RuntimeError("Unexpected audio driver, cancelling trial")

    request("transport", op="loop", enabled=True)
    request("transport", op="play")
    # A sync can return the last pre-play snapshot while WASAPI opens.
    # Wait for an applied revision and delivered audio, before timing edits.
    started = time.monotonic()
    for attempt in range(80):
        state = status()
        if state.get("volume") != 0 or state.get("error"):
            raise RuntimeError(state.get("error") or "Lost application mute")
        if state.get("playing") and state.get("applied_revision") and state.get("frames", 0) > 0:
            verify(state)
            break
        time.sleep(0.05)
    else:
        raise RuntimeError("Playback did not start within 80 status polls")
    startup = {k: state[k] for k in ("gap_frames", "dropouts", "incidents", "render_overruns")}
    startup["polls"] = attempt + 1
    startup["observed_ms"] = round((time.monotonic()-started)*1000, 3)
    time.sleep(0.7)
    state = status()
    verify(state)
    if not state.get("playing") or not state.get("applied_revision"):
        raise RuntimeError("Playback stopped before the first edit")
    generation = state["generation"]
    rows = []
    for i in range(edits):
        if idle:
            time.sleep(idle)
            state = status()
            verify(state)
            if not state.get("sustained_reserve"):
                raise RuntimeError("Shared playback did not reach its idle reserve")
        queued = state.get("queue_ms")
        target = state.get("queue_target")
        before = state["applied_revision"]
        if i % 3 == 0:
            op = dict(op="track.update", id=clip["track"], value=dict(gain_db=-14.1+i*0.2))
        elif i % 3 == 1:
            track["mute"] = not track.get("mute", False)
            op = dict(op="track.update", id=clip["track"], value=dict(mute=track["mute"]))
        else:
            op = dict(op="notes.add", id=clip["content"],
                      notes=[dict(key=46+i, at=120*i, length=100)])
        start = time.perf_counter()
        receipt = request("apply", ops=[op], author="review", base=revision)
        ack = round((time.perf_counter()-start)*1000, 3)
        revision = receipt["revision"]
        time.sleep(0.25)
        state = status()
        verify(state)
        if (state["applied_revision"] != before + 1 or not state["playing"]
                or state["applied_revision"] != state["submitted_revision"]
                or state["generation"] != generation):
            raise RuntimeError(f"Edit {i+1} missed playback or reset the queue")
        rows.append(dict(queued_ms=queued, target_frames=target, journal_ms=ack,
                         kind=("gain", "mute", "note")[i % 3], **edit_timing(state)))
        time.sleep(max(0, start+1-time.perf_counter()))
    state = status()
    verify(state)
    request("transport", op="stop")
    counters = ("gap_frames", "dropouts", "allocations", "dsp_allocations")
    report = {key: state[key] for key in counters + (
        "max_silence", "render_overruns", "min_buffer", "max_buffer", "rate",
        "edit_swaps", "fast_edits", "state_transfers", "device", "requested_frames",
        "stream_latency_us", "queue_target", "graph_ms", "device_ms", "volume")}
    report["shared_event_output"] = state.get("shared_event_output")
    for key in TIMINGS:
        values = [row[key] for row in rows if row[key] is not None]
        if values:
            report[key] = describe_ms(values)
    report["tracks"] = len(project["tracks"])
    report["idle_seconds"] = idle
    report["startup"] = startup
    report["incidents"] = state["incidents"]
    report["missed"] = state.get("missed")
    report["driver_errors"] = state.get("driver_errors")
    report["recent_gaps"] = state.get("recent_gaps")
    report["budget"] = budget(report, edits)
    return dict(summary=report, edits=rows)


def run(exe, source, endpoint, frames, edits, idle):
    with tempfile.TemporaryDirectory() as folder:
        song = Path(folder) / "song"
        song.mkdir()
        shutil.copyfile(source / "ops.jsonl", song / "ops.jsonl")
        for name in ("assets", "originals"):
            if (source / name).is_dir():
                shutil.copytree(source / name, song / name)
        env = agent_env(exe, song, desktop=True)
        server_env = {k: v for k, v in env.items() if k != "ALUJO_AGENT_TOKEN"}
        with subprocess.Popen([exe, "--engine", song], env=server_env) as server:
            try:
                time.sleep(0.85)
                with subprocess.Popen([exe, "--connect", song], env=env, stdin=subprocess.PIPE,
                                      stdout=subprocess.PIPE, text=True, encoding="utf-8") as client:
                    try:
                        result = exercise(client, endpoint, frames, edits, idle)
                    finally:
                        client.stdin.close()
                if server.wait(timeout=6) != 0:
                    raise RuntimeError("Engine exited abnormally")
                return result
            finally:
                if server.poll() is None:
                    server.terminate()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("songs", nargs="+", type=Path)
    parser.add_argument("--exclusive", metavar="OUTPUT", help="Exact WASAPI endpoint name")
    parser.add_argument("--frames", type=int, choices=(128, 256, 512, 1024), default=128)
    parser.add_argument("--edits", type=int, default=12)
    parser.add_argument("--repeat", type=int, default=1)
    parser.add_argument("--summary", type=Path)
    parser.add_argument("--idle", type=float, default=0,
                        help="Wait this many quiet seconds before each shared edit and require the sustained reserve")
    args = parser.parse_args()
    if args.idle and (args.exclusive or not math.isfinite(args.idle) or args.idle < 2.1):
        parser.error("--idle requires shared output and at least 2.1 seconds")
    if args.repeat < 1 or not 3 <= args.edits <= 60:
        parser.error("Use 3 to 60 edits and at least one repeat")
    if args.frames != 128 and not args.exclusive:
        parser.error("Select an exclusive endpoint for buffer comparisons")
    endpoint = ("WASAPI exclusive · " + args.exclusive) if args.exclusive else None
    results, failures = [], []
    for i in range(args.repeat):
        for source in args.songs:
            try:
                result = run(args.exe.resolve(strict=True), source.resolve(strict=True),
                             endpoint, args.frames, args.edits, args.idle)
            except (OSError, RuntimeError, ValueError, KeyError, subprocess.TimeoutExpired) as err:
                failures.append(dict(trial=i+1, song=source.name, error=str(err)))
                print(json.dumps(failures[-1]), flush=True)
                continue
            results.append(result)
            print(json.dumps(result), flush=True)
    rows = [r for result in results for r in result["edits"]]
    totals = dict(idle_seconds=args.idle, endpoint=endpoint or "System default", requested_frames=args.frames,
                  expected_edits=args.repeat*len(args.songs)*args.edits, edits=len(rows),
                  errors=failures, runs=[result["summary"] for result in results])
    for field in TIMINGS:
        values = [row[field] for row in rows if row[field] is not None]
        if values:
            totals[field] = describe_ms(values)
    for field in ("dropouts", "gap_frames", "allocations", "dsp_allocations"):
        totals[field] = sum(s[field] for s in totals["runs"])
    for field in ("missed", "driver_errors"):
        totals[field] = sum(s.get(field) or 0 for s in totals["runs"])
    totals["budget"] = budget(totals, totals["expected_edits"])
    if args.summary:
        args.summary.write_text(json.dumps(totals, indent=2), encoding="utf-8")
    if failures or totals["budget"] in ("interrupted", "incomplete"):
        return 1
    return 0 if totals["budget"] == "pass" else 2


if __name__ == "__main__":
    raise SystemExit(main())
