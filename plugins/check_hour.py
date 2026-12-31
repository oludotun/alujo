"""Validate a complete --nocapture crash_hour transcript. Never controls processes."""
from collections import Counter
from pathlib import Path
import re
import sys


def check(text):
    lines = text.splitlines()
    events = []
    lanes = {}
    native = []
    for line in lines:
        if line.startswith("kill,"):
            parts = line.split(",")
            item = {k: int(v) for k, v in (s.split("=") for s in parts[2:])}
            minute = int(parts[1])
            if (minute != len(events) + 1 or item["lane"] not in (0, 1)
                    or item["pid"] <= 0 or item["age_ms"] not in range(10000)
                    or item["at_ms"] // 60000 != minute - 1
                    or not 0 < item["recovered_us"] < 10_000_000):
                raise ValueError(line)
            events.append(item)
        elif line.startswith("lane="):
            item = {k: int(v) for k, v in (s.split("=") for s in line.split(","))}
            if item["lane"] in lanes:
                raise ValueError(line)
            lanes[item["lane"]] = item
        elif line.startswith("native_frames="):
            native.append({k: int(v) for k, v in (s.split("=") for s in line.split(","))})
    if len(events) != 60 or len(native) != 1 or set(lanes) != {0, 1}:
        raise ValueError("Incomplete hour or missing lane results")
    counts = Counter(e["lane"] for e in events)
    total = native[0]
    print(f"60 restarts, CLAP {counts[0]}, VST3 {counts[1]}, {total['native_frames']} native frames")
    print(f"Oldest checkpoint {max(e['age_ms'] for e in events)} ms")
    print(f"Slowest recovery {max(e['recovered_us'] for e in events)} us")
    print(f"Late blocks: CLAP {lanes[0]['late']}, VST3 {lanes[1]['late']}, native {total['late']}")
    for key, lane in lanes.items():
        if lane["kills"] != counts[key] or lane["late"] or lane["worst_us"] > 40000:
            raise ValueError(f"Lane {key} failed: {lane}")
    if (total["late"] or total["worst_us"] > 40000 or total["native_frames"] != 172800000
            or total["elapsed_ms"] < 3600000
            or not re.search(r"test supervisor::endurance::crash_hour \.\.\. ok", text)
            or "test result: ok. 1 passed; 0 failed" not in text):
        raise ValueError("Missing successful hour, failed native deadlines or incomplete frames")


if __name__ == "__main__":
    try:
        check(Path(sys.argv[1]).read_text(encoding="utf-8-sig"))
    except (ValueError, KeyError) as err:
        raise SystemExit(str(err)) from err
