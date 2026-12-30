"""Verify the archived Phase 0 observations. This does not run hardware tests."""
import csv
import hashlib
import itertools
import math
import re
from pathlib import Path

from compare_matrix import read

BASE = Path(__file__).resolve().parents[1]
RESULTS = BASE / "docs/results/phase0"


def require(condition, message):
    if not condition:
        raise ValueError(message)


def verify_matrix():
    path = RESULTS / "matrix.txt"
    expected = dict(line.split() for line in (
        BASE / "tests/golden/phase0/piece.txt").read_text().splitlines())
    actual = read(path)
    require({str(k): v for k, v in actual.items()} == expected, "Golden PCM mismatch")
    digest = hashlib.sha256(path.read_bytes()).hexdigest()
    report = (RESULTS / "README.md").read_text(encoding="utf-8")
    require(digest in report and all(h in report for h in expected.values()),
            "Digest differs from the published report")
    print("All 96 matrix settings match the three recorded PCM digests.")
    return actual


def verify_plugin_timings():
    wanted = set(itertools.product(["initial", "final"], ["plughost", "clack+vst3"],
                                   ["clap", "vst3"], [64, 128], [1, 10, 50]))
    with (RESULTS / "plugin-latency.csv").open(newline="") as src:
        for row in csv.DictReader(src):
            key = (row["run"], row["host"], row["format"], int(row["frames"]),
                   int(row["instances"]))
            require(key in wanted, f"Duplicate or unexpected cell {key}")
            wanted.remove(key)
            p50, p99, high = (float(row[f"{p}_us"]) for p in ("p50", "p99", "max"))
            require(0 < p50 <= p99 <= high and math.isfinite(high), f"Bad timings {key}")
            if high > key[3] * 1e6 / 48000:
                print(f"Deadline warning {key} maximum {high:.1f} us")
    require(not wanted, f"Missing cells {wanted}")
    print("Both timing passes contain all 24 cells.")


def verify_callbacks(golden):
    text = (RESULTS / "callback.txt").read_text(encoding="utf-8")
    _, active = text.split("stress-final.log\n")
    stress, capture = active.split("capture3.log\n")
    for host in ("clack+vst3", "plughost"):
        require(stress.count(f"{host} 100 verified terminations") == 1, host)
    records = [dict(re.findall(r"(\w+)=(\w+)", line))
               for line in active.splitlines() if line.startswith("rate=")]
    require(len(records) == 3 and capture.count("rate=") == 1, "Missing callback data")
    for r, blocks in zip(records, [500, 500, 0], strict=True):
        require(int(r["plugin_blocks"]) == blocks and int(r["callbacks"]) > 0
                and int(r["frames"]) > 0 and r["errors"] == r["gaps_over_2ms"] == "0",
                f"Unexpected callback counters {r}")
    full = records[-1]
    rate = int(full["rate"])
    require(int(full["frames"]) == rate * 60 and full["hash"] == golden[rate],
            "Full capture differs from 60-second PCM")
    print("Captured PCM and final crash-run counters match the report.")


def verify_ui():
    with (RESULTS / "gpu.csv").open(newline="") as src:
        rows = list(csv.DictReader(src))
    require(any(r["renderer"] == "hybrid" and r["adapter"] == "Intel"
                and r["run"] == "standalone" for r in rows), "Missing standalone run")
    expected = {("egui", "Intel"), ("egui", "NVIDIA"),
                ("slint", "Intel"), ("slint", "NVIDIA"), ("hybrid", "Intel")}
    for row in rows:
        expected.discard((row["renderer"], row["adapter"]))
        period = float(row["seconds"])
        p50, p99, high = (float(row[f"{p}_ms"]) for p in ("p50", "p99", "max"))
        require(period >= 300 and int(row["frames"]) > 0 and
                0 < p50 <= p99 <= high and math.isfinite(high), f"Bad GPU data {row}")
        print(row["renderer"], row["adapter"], row["run"], f"p99 {p99:.3f} ms",
              "within budget" if p99 < 8 else "over budget")
    require(not expected, f"Missing comparisons {expected}")
    print("Preliminary GPU data only. Reference hardware and human review remain open.")


if __name__ == "__main__":
    verify_callbacks(verify_matrix())
    verify_plugin_timings()
    verify_ui()
