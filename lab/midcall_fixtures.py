"""Build isolated instrumented copies of the two pinned Windows gain fixtures."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
CLACK = ROOT / "target" / "fixture-clack"
PIN = "27ca28391b57a61bad4bb5099288a7bf9247350d"


def read(*args):
    return subprocess.check_output(args, cwd=ROOT, encoding="utf-8").strip()


def instrument(path, old, new):
    source = path.read_text(encoding="utf-8")
    if source.count(old) != 1:
        raise RuntimeError(f"Unexpected sample loop in {path}")
    hook = (ROOT / "lab" / "midcall_hook.rs").read_text(encoding="utf-8")
    path.write_text(source.replace(old, new) + "\n" + hook, encoding="utf-8")


def build():
    if os.name != "nt":
        raise RuntimeError("The host lab uses Windows IPC")
    if read("git", "-C", CLACK, "rev-parse", "HEAD") != PIN or read(
            "git", "-C", CLACK, "status", "--porcelain"):
        raise RuntimeError("Run lab/fixtures.ps1 with the pinned Clack checkout first")
    metadata = json.loads(read("cargo", "metadata", "--locked", "--offline",
                               "--manifest-path", "lab/Cargo.toml", "--format-version", "1",
                               "--filter-platform", "x86_64-pc-windows-msvc"))
    vst = next(Path(p["manifest_path"]).parent for p in metadata["packages"]
               if p["name"] == "vst3" and p["version"] == "0.3.0")
    out = Path(tempfile.mkdtemp(prefix="midcall-", dir=ROOT / "target"))
    # Never patch the registry, original examples or ordinary gain binaries.
    for name, src in [("clack", CLACK), ("vst3", vst)]:
        shutil.copytree(src, out / name, ignore=shutil.ignore_patterns(".git", "target"))
    with (out / "vst3/Cargo.toml").open("a", encoding="utf-8") as manifest:
        manifest.write("\n[workspace]\n")
    instrument(out / "clack/plugin/examples/gain/src/lib.rs", "for sample in buf.iter_mut() {",
               "for (i, sample) in buf.iter_mut().enumerate() {\n"
               "                    if i == 63 && *sample == 0.8125 { alujo_midcall(); }")
    instrument(out / "vst3/examples/gain.rs", "output_l[i] = gain * input_l[i];",
               "if i == 63 && input_l[i] == 0.8125 { alujo_midcall(); }\n"
               "            output_l[i] = gain * input_l[i];")
    for name, args, dll, ext in [
        ("clack", ["-p", "clack-plugin-gain"], "clack_plugin_gain.dll", "clap"),
        ("vst3", ["--example", "gain"], "examples/gain.dll", "vst3"),
    ]:
        dest = out / "build" / name
        subprocess.run(["cargo", "build", "--release", "--offline", "-j", "1",
                        "--target-dir", dest, *args], cwd=out / name, check=True)
        shutil.copyfile(dest / "release" / dll, out / ("gain." + ext))
    print(out)


if __name__ == "__main__":
    build()
