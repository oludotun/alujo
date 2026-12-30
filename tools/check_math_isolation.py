"""Verify the active DSP dependencies with the UI and host selected together."""
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]


def tree(*args):
    return subprocess.check_output(
        ["cargo", "tree", "--manifest-path", str(ROOT / "lab/Cargo.toml"),
         "--locked", "--edges", "normal", "--prefix", "none", "--format", "{p}|{f}",
         *args], text=True, cwd=ROOT).splitlines()


dsp = tree("-p", "alujo-dsp")
combined = tree("--workspace")
private = [line for line in combined if line.startswith("alujo-libm ")]
if not private or any(not line.removesuffix(" (*)").endswith("|") for line in private):
    raise SystemExit(f"Unexpected combined audio math features: {private}")
if private[0] not in dsp or any(line.startswith("libm ") for line in dsp):
    raise SystemExit(f"DSP must depend exclusively on private math: {dsp}")
print("DSP uses private math with no features in the combined host/UI build.")
