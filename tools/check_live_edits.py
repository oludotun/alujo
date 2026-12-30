"""Run a muted edit trial through the desktop engine and a real journal.

Example after building alujo-desktop with --features rt-audit
    python tools/check_live_edits.py desktop/target/release/alujo-desktop.exe SONG [SONG ...]
Use local projects with an instrument clip. Each run operates on a temporary copy.
"""
import json
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def exercise(client):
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
    request("transport", op="loop", enabled=True)
    request("transport", op="play")
    time.sleep(0.7)
    state = status()
    if not state["playing"] or not state["applied_revision"]:
        raise RuntimeError(state["error"] or "Playback did not start")
    startup = {k: state[k] for k in ("gap_frames", "dropouts", "incidents", "render_overruns")}
    generation = state["generation"]
    rows = []
    for i in range(12):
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
        if (state["applied_revision"] <= before or not state["playing"]
                or state["generation"] != generation):
            raise RuntimeError(f"Edit {i+1} missed playback or reset the queue")
        estimate = state["estimated_output_us"]
        rows.append(dict(kind=("gain", "mute", "note")[i % 3], journal_ms=ack,
                         callback_ms=state["edit_callback_us"]/1000,
                         estimated_output_ms=estimate/1000 if estimate else None))
        time.sleep(max(0, start+1-time.perf_counter()))
    state = status()
    request("transport", op="stop")
    counters = ("gap_frames", "dropouts", "allocations", "dsp_allocations")
    report = {key: state[key] for key in counters + (
        "max_silence", "render_overruns", "min_buffer", "max_buffer", "rate",
        "edit_swaps", "fast_edits", "state_transfers")}
    for key in ("journal_ms", "callback_ms", "estimated_output_ms"):
        values = [row[key] for row in rows if row[key] is not None]
        if values:
            report[key] = dict(median=statistics.median(values), maximum=max(values))
    report["tracks"] = len(project["tracks"])
    report["startup"] = startup
    report["incidents"] = state["incidents"]
    print(json.dumps(dict(summary=report, edits=rows)), flush=True)
    if any(state[key] for key in counters) or report["callback_ms"]["maximum"] > 50:
        raise RuntimeError("Playback continuity, allocation or callback budget failed")


def run(exe, source):
    with tempfile.TemporaryDirectory() as folder:
        song = Path(folder) / "song"
        song.mkdir()
        shutil.copyfile(source / "ops.jsonl", song / "ops.jsonl")
        for name in ("assets", "originals"):
            if (source / name).is_dir():
                shutil.copytree(source / name, song / name)
        with subprocess.Popen([exe, "--engine", song]) as server:
            try:
                time.sleep(0.85)
                with subprocess.Popen([exe, "--connect", song], stdin=subprocess.PIPE,
                                      stdout=subprocess.PIPE, text=True, encoding="utf-8") as client:
                    try:
                        exercise(client)
                    finally:
                        client.stdin.close()
                server.wait(timeout=6)
            finally:
                if server.poll() is None:
                    server.terminate()


if __name__ == "__main__":
    if len(sys.argv) < 3:
        raise SystemExit(__doc__)
    for path in sys.argv[2:]:
        run(Path(sys.argv[1]).resolve(strict=True), Path(path).resolve(strict=True))
