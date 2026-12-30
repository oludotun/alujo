"""Require every setting on every platform. A new Rust may change the baseline."""
import itertools
import re
import sys
from pathlib import Path


def read(path):
    rows = {}
    for line in path.read_text(encoding="ascii").splitlines():
        rate, threads, simd, size, digest = line.split()
        key = int(rate), int(threads), simd, int(size)
        if key in rows or not re.fullmatch("[0-9a-f]{64}", digest):
            raise ValueError(f"Bad or duplicate row in {path}: {line}")
        rows[key] = digest
    required = set(itertools.product([44100, 48000, 96000], [1, 2, 8, 24],
                                     ["false", "true"], [64, 128, 441, 1024]))
    if set(rows) != required:
        raise ValueError(f"{path}: incorrect settings {set(rows) ^ required}")
    hashes = {}
    for key, digest in rows.items():
        if hashes.setdefault(key[0], digest) != digest:
            raise ValueError(f"{path}: differing PCM at {key}")
    return hashes


def main(root, full):
    golden = Path(__file__).resolve().parents[1] / "tests/golden/phase0/piece.txt"
    expected = {int(s.split()[0]): s.split()[1] for s in golden.read_text().splitlines()}
    newer = None
    for machine in ["windows-2025", "ubuntu-24.04", "ubuntu-24.04-arm", "macos-15"]:
        base = root / ("pcm-" + machine)
        for number in range(1, 4 if full else 2):
            hashes = read(base / f"run{number}.txt")
            if hashes != expected:
                raise ValueError(f"{machine} run {number}: {hashes} vs {expected}")
            print(machine, number, hashes)
        if full:
            hashes = read(base / "next.txt")
            if newer is not None and newer != hashes:
                raise ValueError(f"Next Rust differs by platform on {machine}: {hashes}")
            newer = hashes
    if full:
        print("Rust 1.96.0", newer, "matches Rust 1.95.0:", newer == expected)


if __name__ == "__main__":
    main(Path(sys.argv[1]), sys.argv[2] == "workflow_dispatch")
