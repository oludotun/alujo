"""Prepare randomized A/B files from compare_stretch. Keep the key private."""
import argparse
import csv
from pathlib import Path
import secrets
import shutil


def prepare(directory):
    cases = sorted(directory.glob("*-rust.wav"))
    if not cases or any(not other(x).is_file() for x in cases):
        raise ValueError("Expected pairs from compare_stretch with a supplied WAV")
    rng = secrets.SystemRandom()
    rng.shuffle(cases)
    dest = directory / "listener"
    dest.mkdir()
    with (directory / "key.csv").open("x", newline="") as answers, (
        dest / "preferences.csv"
    ).open("x", newline="") as form:
        key, ballot = csv.writer(answers), csv.writer(form)
        key.writerow(["trial", "settings", "rust_side"])
        ballot.writerow(["trial", "preference (A/B/tie)", "notes"])
        for i, rust in enumerate(cases, 1):
            choices = [rust, other(rust)]
            rng.shuffle(choices)
            for side, path in zip("AB", choices):
                shutil.copyfile(path, dest / f"{i:02}-{side}.wav")
            key.writerow([i, rust.name.removesuffix("-rust.wav"), "AB"[choices.index(rust)]])
            ballot.writerow([i, "", ""])


def other(rust):
    return rust.with_name(rust.name.removesuffix("-rust.wav") + "-cpp.wav")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    prepare(parser.parse_args().directory)
