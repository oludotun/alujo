"""Check the negative controls as well as the successes in a fixture report."""
from collections import Counter
import json
from pathlib import Path
import sys

rows = json.loads((Path(sys.argv[1]) / "results.json").read_text(encoding="utf8"))
counts = Counter(r["result"] for r in rows)
expected = Counter(Stable=4, Varies=1, Fails=1, Blocked=1)
if counts != expected:
    raise SystemExit(f"unexpected fixture classifications: {counts}")
for r in rows:
    if r["result"] == "Blocked":
        if r["plugin"]["name"] != "crash.vst3":
            raise SystemExit("wrong fixture blocked")
        continue
    name = r["plugin"]["file"]
    outcome = {"fails.vst3": "Fails", "varies.vst3": "Varies"}.get(name, "Stable")
    if r["result"] != outcome:
        raise SystemExit(f"{name} expected {outcome}")
    if r["result"] == "Fails":
        if (not r.get("error") or r["trial"] != "restore"
                or r["stage"] != "restart and restore" or r["baseline"]["equal"] is not True
                or r["changed"]["equal"] is not True or r["saved"]["component"]["bytes"] != 8):
            raise SystemExit("missing restore diagnostic")
        continue
    if r["frames"] != 480000 or r["rate"] != 48000:
        raise SystemExit("incomplete run")
    if r["result"] == "Varies" and not {
        "difference_dbfs", "unaligned_difference_dbfs", "first_unequal_frame", "last_unequal_frame",
        "first_block", "remainder"
    }.issubset(r["baseline"]):
        raise SystemExit("missing mismatch diagnostics")
print(counts)
