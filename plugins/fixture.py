"""Build a disposable sample-accurate variant of the pinned Clack example."""
import pathlib
import shutil
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[1]
SRC = ROOT / "target/fixture-clack"
PIN = "27ca28391b57a61bad4bb5099288a7bf9247350d"


def build(editor=False):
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
    if editor:
        manifest = src.parent.parent / "Cargo.toml"
        manifest.write_text(manifest.read_text(encoding="utf-8").replace(
            '"params", "state"', '"params", "state", "gui"'), encoding="utf-8")
        for module in ("window", "clap"):
            shutil.copyfile(ROOT / f"plugins/editor_fixture/{module}.rs", src.parent / f"{module}.rs")
        text = text.replace("mod params;", "mod params;\n#[allow(unsafe_code)] mod window;\nmod clap;")
        text = text.replace(".register::<PluginState>();",
                            ".register::<PluginState>().register::<clack_extensions::gui::PluginGui>();")
    else:
        text = text.replace(loop, "for sample in &mut buf[event_batch.sample_bounds()] {")
    src.write_text(text, encoding="utf-8")
    subprocess.run(["cargo", "build", "--release", "--offline", "-j", "1",
                    "-p", "clack-plugin-gain", "--target-dir", dest / "build"],
                   cwd=work, check=True)
    name = {"win32": "clack_plugin_gain.dll", "linux": "libclack_plugin_gain.so",
            "darwin": "libclack_plugin_gain.dylib"}[sys.platform]
    return shutil.copyfile(dest / "build/release" / name, dest / "gain.clap")


if __name__ == "__main__":
    print(build(editor=sys.argv[1:] == ["--editor"]))
