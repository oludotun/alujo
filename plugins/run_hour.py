"""Run a prebuilt Windows crash-hour test below normal playback priority."""
from pathlib import Path
import argparse
import os
import subprocess

from check_hour import check


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("clock", type=Path, help="release bridge unit-test executable")
    parser.add_argument("log", type=Path, help="new transcript file")
    args = parser.parse_args()
    if os.name != "nt":
        parser.error("The crash-hour fixtures require Windows")
    for key in ("ALUJO_TEST_HOST", "ALUJO_TEST_CLAP", "ALUJO_TEST_VST_STATE"):
        if not Path(os.environ.get(key, "")).is_file():
            parser.error(f"Missing test file for {key}")
    # Keep this clock and its two children above idle builds and below normal
    # playback. No scheduling changes to the caller, devices or existing jobs.
    with args.log.open("xb") as log:
        result = subprocess.run(
            [args.clock.resolve(strict=True), "--exact", "supervisor::endurance::crash_hour",
             "--ignored", "--nocapture"],
            stdout=log, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL,
            creationflags=subprocess.BELOW_NORMAL_PRIORITY_CLASS | subprocess.CREATE_NO_WINDOW,
        )
    result.check_returncode()
    check(args.log.read_text(encoding="utf-8"))


if __name__ == "__main__":
    main()
