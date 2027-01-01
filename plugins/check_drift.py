"""Check strict failure and both prepared comparisons on the altered-gain VST3."""
import json
from pathlib import Path
import sys

row, = json.loads((Path(sys.argv[1]) / "results.json").read_text(encoding="utf8"))
if (row["plugin"]["file"] != "drift.vst3" or row["result"] != "Fails"
        or row["immediate_equal"] is not False or row["restore"] is not None
        or row["saved"]["component"] == row["immediate"]["component"]):
    raise SystemExit("Expected strict component state failure before audio comparison")

for control in ("settled", "continuous"):
    trial = row[control]
    replay = trial["with_override"]
    if (trial["reference"]["equal"] is not True or trial["restore"]["equal"] is not False
            or trial["saved"] != replay["saved"] or trial["after_block_equal"] is not False
            or replay["after_block_equal"] is not True or replay["audio"]["equal"] is not True):
        raise SystemExit(f"{control} did not isolate state-only drift from override recovery")
print("Strict state failure preserved. Both controls recovered with explicit overrides.")
