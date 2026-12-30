"""Compile intentional violations and require a Clippy error at every marked line."""
import json
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/f3/violations.rs"


def main():
    target = ROOT / "target"
    target.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=target) as tmp:
        crate = Path(tmp)
        (crate / "lib.rs").write_bytes(FIXTURE.read_bytes())
        (crate / "Cargo.toml").write_text(
            '[workspace]\n[package]\nname="f3-check"\nversion="0.0.0"\nedition="2024"\n'
            '[lib]\npath="lib.rs"\n', encoding="ascii")
        run = subprocess.run(
            ["cargo", "clippy", "--offline", "--message-format=json", "--",
             "-Dclippy::disallowed_methods", "-Dclippy::disallowed_types"],
            cwd=crate, capture_output=True, text=True)
    rejected = set()
    for line in run.stdout.splitlines():
        msg = json.loads(line).get("message")
        if not msg or msg["level"] != "error":
            continue
        code = (msg["code"] or {}).get("code")
        if code not in ("clippy::disallowed_methods", "clippy::disallowed_types"):
            raise SystemExit(msg["rendered"])
        rejected.update(s["line_start"] for s in msg["spans"] if s["is_primary"])
    marked = {i for i, line in enumerate(FIXTURE.read_text().splitlines(), 1) if "// reject" in line}
    if not run.returncode or not marked or rejected != marked:
        raise SystemExit(f"Missing rejections {marked-rejected}, unexpected {rejected-marked}\n{run.stderr}")
    print(f"Clippy rejected all {len(marked)} F3 violations.")


if __name__ == "__main__":
    main()
