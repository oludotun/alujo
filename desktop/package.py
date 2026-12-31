"""Build a native unsigned Alujo desktop archive from the locked workspace."""
import argparse
import hashlib
import json
import platform
import plistlib
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

BASE = Path(__file__).resolve().parent
SYSTEM = {"win32": "Windows", "linux": "Linux", "darwin": "macOS"}[sys.platform]
CPU = {"AMD64": "x64", "x86_64": "x64", "aarch64": "arm64"}.get(
    platform.machine(), platform.machine()
)
EXE = ".exe" if SYSTEM == "Windows" else ""


def run(*args):
    return subprocess.check_output(args, cwd=BASE).decode("utf-8")


def notices(dest, metadata):
    """Keep third-party notices with the binary, including font licences."""
    items = []
    for dep in metadata["packages"]:
        if dep["source"] is None:
            continue
        src = Path(dep["manifest_path"]).parent
        label = f"{dep['name']}-{dep['version']}"
        items.append(f"{label}  {dep['license'] or 'See package licence'}")
        for path in src.rglob("*"):
            if not path.is_file() or path.is_symlink():
                continue
            font_notice = (
                dep["name"] == "epaint_default_fonts"
                and path.parent == src / "fonts"
                and path.suffix == ".txt"
            )
            if not (font_notice or path.name.lower().startswith(("license", "licence", "copying", "notice", "ofl."))
                    or str(path) == dep["license_file"]):
                continue
            if path.suffix.lower() not in ("", ".txt", ".md", ".rst", ".html", ".mit", ".apache"):
                continue
            target = dest / "notices" / label / path.relative_to(src)
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(path, target)
    (dest / "DEPENDENCIES.txt").write_text("\n".join(sorted(items)) + "\n", encoding="utf-8")
    for src in ("LICENSE", "LICENSE-APACHE", "LICENSE-MIT"):
        shutil.copyfile(BASE.parent / src, dest / f"{src}.txt")
    for path in (BASE.parent / "crates/analysis/notices").glob("Signalsmith-*.txt"):
        shutil.copyfile(path, dest / path.name)
    libm = BASE.parent / "vendor/alujo-libm"
    for path in libm.glob("LICENSE*"):
        shutil.copyfile(path, dest / f"ALUJO-LIBM-{path.name}")


def package():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--skip-build", action="store_true", help="Use a previously built release")
    parser.add_argument("--out", type=Path, default=BASE / "target/packages")
    opts = parser.parse_args()
    features = []
    sdk = None
    if SYSTEM == "Windows" and CPU == "x64":
        from asio_build import CACHE, prepare, SDK
        sdk = CACHE / "ASIOSDK" if opts.skip_build else prepare()
        features = ["--features", "asio"]
    host_args = ["--manifest-path", str(BASE.parent / "plugins/Cargo.toml")]
    if not opts.skip_build:
        subprocess.run(
            ["cargo", "build", "--release", "--locked", "--bin", "alujo-plugin-host", *host_args],
            check=True, cwd=BASE,
        )
        subprocess.run(
            ["cargo", "build", "--release", "--locked", "--bin", "alujo-desktop", *features],
            check=True, cwd=BASE,
        )
    triple = next(line.split(" ", 1)[1] for line in run("rustc", "-vV").splitlines()
                  if line.startswith("host: "))
    meta = json.loads(run("cargo", "metadata", "--locked", "--format-version", "1",
                          "--filter-platform", triple, *features))
    version = next(p["version"] for p in meta["packages"] if p["name"] == "alujo-desktop")
    stem = f"Alujo-{version}-{SYSTEM}-{CPU}"
    binary = Path(meta["target_directory"]) / "release" / ("alujo-desktop" + EXE)
    host = json.loads(run("cargo", "metadata", "--locked", "--format-version", "1",
                          "--filter-platform", triple, *host_args))
    helper = Path(host["target_directory"]) / "release" / ("alujo-plugin-host" + EXE)
    meta["packages"] = list({p["id"]: p for p in meta["packages"] + host["packages"]}.values())
    build = json.loads(run(str(binary), "--audio-build"))
    if build != {"version": version, "asio": bool(sdk), "rt_audit": False}:
        raise RuntimeError(f"Unexpected desktop build {build}. Rebuild without --skip-build.")
    dest = opts.out.resolve()
    dest.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as td:
        root = Path(td) / "Alujo"
        executable = root / ("Alujo" + EXE)
        resources = root
        if SYSTEM == "macOS":
            root = root.with_suffix(".app")
            resources = root / "Contents/Resources"
            executable = root / "Contents/MacOS/Alujo"
            resources.mkdir(parents=True)
            with (root / "Contents/Info.plist").open("wb") as f:
                plistlib.dump({
                    "CFBundleExecutable": "Alujo", "CFBundleName": "Alujo",
                    "CFBundleIdentifier": "io.github.oludotun.alujo",
                    "CFBundleShortVersionString": version, "CFBundleVersion": version,
                    "CFBundlePackageType": "APPL", "NSHighResolutionCapable": True,
                }, f)
        executable.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(binary, executable)
        shutil.copy2(helper, executable.parent / helper.name)
        notices(resources, meta)
        if sdk:
            notice = resources / "notices/ASIO-SDK-2.3.5"
            notice.mkdir(parents=True)
            shutil.copyfile(sdk / "LICENSE.txt", notice / "LICENSE.txt")
            with (resources / "DEPENDENCIES.txt").open("a", encoding="utf-8") as f:
                print("ASIO SDK 2.3.5  GPL-3.0", file=f)
                print("ASIO is a registered trademark of Steinberg Media Technologies GmbH", file=f)
                print("SDK source", SDK[0], file=f)
        for path in (*BASE.glob("*.md"), BASE.parent / "docs/results/phase2/piano.md",
                     BASE.parent / "docs/results/phase4/printing.md"):
            guide = path.read_text(encoding="utf-8")
            guide = guide.replace("../docs/results/phase2/piano.md", "piano.md")
            guide = guide.replace("../docs/results/phase4/printing.md", "printing.md")
            if path.name == "printing.md":
                guide = guide.replace("](desktop.md)", "](https://github.com/oludotun/alujo/blob/main/docs/results/phase4/desktop.md)")
            for prefix in ("../../../desktop/", "../../spec/", "../.github/", "../../../plugins/", "../../../.github/"):
                if f"]({prefix}" not in guide:
                    continue
                repo_path = (path.parent / prefix).resolve().relative_to(BASE.parent)
                guide = guide.replace(f"]({prefix}", f"](https://github.com/oludotun/alujo/blob/main/{repo_path.as_posix()}/")
            (resources / path.name).write_text(guide, encoding="utf-8")
        if SYSTEM == "macOS":
            archive = dest / (stem + ".zip")
            subprocess.run(["ditto", "-c", "-k", "--keepParent", root, archive], check=True)
        else:
            fmt = "zip" if SYSTEM == "Windows" else "gztar"
            archive = Path(shutil.make_archive(str(dest / stem), fmt, td, root.name))
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    Path(str(archive) + ".sha256").write_text(f"{digest}  {archive.name}\n", encoding="ascii")
    print(archive)


if __name__ == "__main__":
    package()
