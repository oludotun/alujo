"""Validate the host lab's mid-call termination transcript without opening audio."""
import argparse
from pathlib import Path
import re

DEFAULT = Path(__file__).resolve().parents[1] / "docs/results/phase4/midcall.txt"


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def fields(line):
    return dict(re.findall(r"(\w+)=([0-9a-f]+)\b", line))


def verify(text):
    lines = text.splitlines()
    require(len(lines) == 408, "Expected two 200-trial runs with four footer lines each")
    for start, host in ((0, "direct"), (204, "plughost")):
        previous = 0
        for i, line in enumerate(lines[start:start+200]):
            tag, backend, index, kind, pid, entered, blocked, after, code = line.split(",")
            require((tag, backend, int(index), kind) ==
                    ("kill", host, i + 1, ("clap", "vst3")[i % 2]), f"Wrong trial {line}")
            require(int(pid) > 0 and int(code) not in (0, 87, 88), f"Missing forced exit {line}")
            require(previous < int(entered) < int(blocked) < int(after), f"Callback stalled {line}")
            previous = int(after)
        live, silent, offline, verdict = lines[start+200:start+204]
        a, b = fields(live), fields(offline)
        require(verdict == f"verified {host} 200 mid-call terminations", "Missing verdict")
        require("silent_preroll_gaps" in fields(silent), "Missing startup report")
        require(int(a["rate"]) == 48000 and int(a["plugin_blocks"]) == 200, "Wrong workload")
        require(int(a["callbacks"]) >= previous, "Missing callbacks")
        require(int(b["live_blocks"]) == (int(a["frames"]) + 63) // 64, "Live graph stalled")
        require(int(b["min_frames"]) * int(a["callbacks"]) <= int(a["frames"]) <=
                int(b["max_frames"]) * int(a["callbacks"]), "Inconsistent frame counts")
        require(all(int(n) == 0 for n in (a["errors"], a["gaps_over_2ms"],
                                          b["overruns"], b["node_faults"])), "Playback fault")
        require(len(a["hash"]) == 64 and a["hash"] == b["offline_hash"], "Native PCM changed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("transcript", type=Path, nargs="?", default=DEFAULT)
    verify(parser.parse_args().transcript.read_text(encoding="utf-8-sig"))
    print("Verified 400 mid-call terminations, callback progress and both native PCM comparisons.")
