"""Verify the archived Phase 0 observations. This does not run hardware tests."""
import csv
import hashlib
import itertools
import math
import re
from pathlib import Path

from check_midcall import DEFAULT as MIDCALL, verify as verify_midcall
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


def verify_live(golden):
    text = (RESULTS / "live-final.txt").read_text(encoding="ascii")
    data = dict(re.findall(r"(\w+)=(\w+)", text))
    rate, frames = int(data["rate"]), int(data["frames"])
    require(data["hash"] == data["offline_hash"] == golden[rate], "Live PCM drift")
    require(frames == 60 * rate and int(data["live_blocks"]) == (frames + 63) // 64,
            "Live graph did not generate the full capture")
    size = int(data["min_frames"])
    require(size == int(data["max_frames"]) and frames == size * int(data["callbacks"]),
            "Inconsistent fixed-size device capture")
    require(all(data[key] == "0" for key in
                ("node_faults", "overruns", "errors", "gaps_over_2ms", "plugin_blocks")),
            "Live capture fault or plugin return")
    require(0 < int(data["peak_callback_us"]) * rate <= size * 1_000_000,
            "Callback exceeded its device period")
    print("Live generation, timing and scalar reference match the golden capture.")


def verify_speed(golden):
    for variant in ("before", "after"):
        path = RESULTS / f"render-{variant}.txt"
        header, _, *rows = path.read_text(encoding="ascii").splitlines()
        require(header.endswith(golden[48000]), "Timed render PCM drift")
        expected = set(itertools.product([1, 2, 8, 24], ["false", "true"]))
        for row in rows:
            workers, mode, *times = row.split()
            expected.remove((int(workers), mode))
            median, multiple, low, high = map(float, times)
            require(0 < low <= median <= high and math.isfinite(high)
                    and abs(60000 / median - multiple) < 0.06, f"Bad timing {row}")
        require(not expected, f"Missing timings {expected}")
    rows = (RESULTS / "mix-final.txt").read_text(encoding="ascii").splitlines()
    require(len(rows) == 3, "Missing block benchmark")
    for name, row in zip(("Scalar", "Sse2", "Avx2"), rows, strict=True):
        require(row.startswith(f"Backend({name}) "), "Unexpected backend")
        values = dict(re.findall(r"(\w+)=([0-9.]+)", row))
        require(set(values) == {"send_ns", "return_ns", "per_tap_return_ns"}
                and all(math.isfinite(float(v)) and float(v) > 0 for v in values.values()),
                f"Bad block timing {row}")
    print("Both render benchmarks and all block timings are present.")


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
    golden = verify_matrix()
    verify_live(golden)
    verify_speed(golden)
    verify_callbacks(golden)
    verify_plugin_timings()
    verify_midcall(MIDCALL.read_text(encoding="utf-8-sig"))
    verify_midcall(MIDCALL.with_name("midcall-repeat.txt").read_text(encoding="utf-8-sig"))
    print("Confirmed both archived mid-call runs and native PCM comparisons.")
    verify_ui()
