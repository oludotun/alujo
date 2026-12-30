"""Independently check the original trial directories from a Windows host.
Requires NumPy, Docker Desktop and a Linux build. No network in replay.
"""
import json
import sys
import subprocess
import wave
from pathlib import Path
import numpy as np

root = Path(__file__).resolve().parents[1]
arranged = "--arranged" in sys.argv
trials = root / ("target/arranged" if arranged else "target/trials")
binary = root / "target/x86_64-unknown-linux-musl/release/alujo"
assert binary.is_file()


def sound(path):
    peak = 0
    with wave.open(str(path)) as f:
        assert f.getnchannels() == 2 and f.getsampwidth() == 3
        while block := f.readframes(65536):
            raw = np.frombuffer(block, dtype=np.uint8).reshape(-1, 3).astype(np.int32)
            samples = (raw[:, 2] << 24 | raw[:, 1] << 16 | raw[:, 0] << 8) >> 8
            peak = max(peak, int(np.abs(samples).max()))
    return peak > 838  # above -80 dBFS, safely above the dither floor


def run():
    script = """
set -eu
cp /input/alujo /tmp/alujo
chmod +x /tmp/alujo
for id in a1 a2 a3 a4 a5 b1 b2 b3 b4 b5; do
    dir="/tmp/$id"
    mkdir "$dir"
    cp "/songs/$id/ops.jsonl" "/songs/$id/receipt.json" "$dir/"
    mkdir "$dir/exports"
    cp "/songs/$id/exports/"*.wav "$dir/exports/"
    /tmp/alujo replay "$dir" --json
    /tmp/alujo verify "$dir/receipt.json" --json
done
"""
    if arranged:
        script = script.replace('\ndone\n', '\n    /tmp/alujo analyze "$dir" --production --json\ndone\n')
    # Bind only the trial area and build directory. All writes are ephemeral.
    cmd = ["docker", "run", "--rm", "--network", "none",
           "-v", f"{binary.parent}:/input:ro", "-v", f"{trials}:/songs:ro",
           "ubuntu:26.04", "sh", "-c", script]
    proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, text=True)
    rows = []
    for group in ("a", "b"):
        for i, target in enumerate([-16, -18, -14, -17, -19], 1):
            name = f"{group}{i}"
            project = trials / name
            snapshot = json.loads((project / "project.json").read_text(encoding="utf8"))["project"]
            receipt = json.loads((project / "receipt.json").read_text(encoding="utf8"))
            master, *stems = receipt["outputs"]
            m = master["measurements"]
            sounding = sum(sound(project / s["file"]) for s in stems
                           if s["name"] in snapshot["tracks"]
                           and snapshot["tracks"][s["name"]]["kind"] == "instrument")
            duration = master["frames"] / receipt["rate"]
            sections = sorted(snapshot["sections"].values(), key=lambda v: v["at"])
            calls = [json.loads(line)["request"] for line in (project / "calls.jsonl").read_text(encoding="utf8").splitlines()]
            edits = sum(1 for request in calls if isinstance(request, dict) and request["name"] == "apply")
            result = [proc.stdout.readline().strip() for _ in range(2)]
            print(name, result, flush=True)
            replay, verify = map(json.loads, result)
            production = {}
            if arranged:
                production = json.loads(proc.stdout.readline())
                ops = [op for entry in (project / "ops.jsonl").read_text(encoding="utf8").splitlines()
                       for op in json.loads(entry)["ops"]]
                production["pattern_tracks"] = len({o["track"] for o in ops if o["op"] == "pattern.place"})
                print(name, production, flush=True)
            passed = (verify.get("verified") and verify["pcm_hash"] == master["pcm_hash"]
                      and replay["project_hash"] == receipt["project_hash"] and edits > 0
                      and (not arranged or (production["passed"] and production["pattern_tracks"] >= 6))
                      and 110 <= duration <= 130 and len(sections) >= 3 and sounding >= 6
                      and len({x["at"] for x in sections}) >= 3 and m["clipped_frames"] == 0
                      and m["true_peak_dbtp"] <= 0 and abs(m["lufs_i"] - target) <= 1)
            rows.append(dict(id=name, edits=edits, seconds=duration, tracks=sounding,
                             sections=[x["name"] for x in sections], target=target, lufs=m["lufs_i"],
                             dbtp=m["true_peak_dbtp"], clipped=m["clipped_frames"],
                             project_hash=replay["project_hash"], pcm_hash=verify["pcm_hash"],
                             files=verify["files"], passed=bool(passed)))
            if arranged:
                rows[-1]["production"] = production
            (trials / "report.json").write_text(json.dumps(rows, indent=2) + "\n", encoding="utf8")
    assert proc.wait() == 0 and sum(row["passed"] for row in rows) >= 9


if __name__ == "__main__":
    run()
