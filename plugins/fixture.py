"""Build a disposable sample-accurate variant of the pinned Clack example."""
import pathlib
import shutil
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[1]
SRC = ROOT / "target/fixture-clack"
PIN = "27ca28391b57a61bad4bb5099288a7bf9247350d"


def build():
    revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=SRC)
    dirty = subprocess.check_output(["git", "status", "--porcelain"], cwd=SRC)
    if revision.decode().strip() != PIN or dirty:
        raise RuntimeError("Expected the clean Clack checkout from lab/fixtures.ps1")
    dest = pathlib.Path(tempfile.mkdtemp(prefix="gain-offsets-", dir=ROOT / "target"))
    work = dest / "clack"
    shutil.copytree(SRC, work, ignore=shutil.ignore_patterns("target", ".git"))
    src = work / "plugin/examples/gain/src/lib.rs"
    text = src.read_text(encoding="utf-8")
    loop = "for sample in buf.iter_mut() {"
    if text.count(loop) != 1:
        raise RuntimeError("Unexpected gain fixture source")
    src.write_text(text.replace(loop, "for sample in &mut buf[event_batch.sample_bounds()] {"),
                   encoding="utf-8")
    subprocess.run(["cargo", "build", "--release", "--offline", "-j", "1",
                    "-p", "clack-plugin-gain", "--target-dir", dest / "build"],
                   cwd=work, check=True)
    name = {"win32": "clack_plugin_gain.dll", "linux": "libclack_plugin_gain.so",
            "darwin": "libclack_plugin_gain.dylib"}[sys.platform]
    return shutil.copyfile(dest / "build/release" / name, dest / "gain.clap")


if __name__ == "__main__":
    print(build())
