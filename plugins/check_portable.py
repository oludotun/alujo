"""Replay the pinned Windows transfer case in an offline Linux container.

Pass the relocated project from portable_instrument and a static Linux CLI.
Only the CLI and the needed project data are streamed to a throwaway tmpfs.
"""
import argparse
import io
import json
from pathlib import Path
import re
import subprocess
import tarfile

IMAGE = "alpine:3.22.1"


def container(files, command):
    data = io.BytesIO()
    with tarfile.open(fileobj=data, mode="w") as tar:
        for name, path in files.items():
            if not path.is_file() or path.is_symlink():
                raise ValueError(f"Expected regular file: {path}")
            info = tarfile.TarInfo(name)
            info.mode = 0o700 if "/" not in name else 0o600
            info.size = path.stat().st_size
            with path.open("rb") as src:
                tar.addfile(info, src)
    result = subprocess.run([
        "docker", "run", "--pull=never", "--rm", "-i", "--network=none",
        "--user=65534:65534", "--cap-drop=ALL", "--security-opt=no-new-privileges",
        "--read-only", "--tmpfs=/work:rw,exec,size=96m,mode=1777",
        "--cpus=1", "--memory=384m", "--pids-limit=32", IMAGE,
        "sh", "-ec", "cd /work && tar xf - && " + command,
    ], input=data.getvalue(), capture_output=True, timeout=90)
    if result.returncode:
        raise RuntimeError(result.stdout.decode() + result.stderr.decode())
    return result.stdout.decode()


def verify(cli, project):
    files = {"alujo": cli}
    for name in ("ops.jsonl", "project.json", "receipt.json", "exports/master.wav"):
        files["project/" + name] = project / name
    receipt = json.loads(files["project/receipt.json"].read_bytes())
    for device, fmt in (("dev_voice", "clap"), ("dev_gain", "vst3")):
        record = receipt["freezes"][device]
        key = record["pcm"]
        if not re.fullmatch("[0-9a-f]{64}", key) or record["plugin"]["format"] != fmt:
            raise ValueError("Expected the CLAP instrument and varying VST3 gain prints")
        name = f"assets/{key}.freeze"
        files["project/" + name] = project / name
    # The receipt and output must agree before any negative control.
    result = container(files, r"""
        check() { ./alujo verify project/receipt.json; }
        check
        reject() {
            code=0
            check > negative.log 2>&1 || code=$?
            if [ "$code" != 3 ]; then cat negative.log; exit 1; fi
            echo "Rejected $1 (exit $code)"
        }
        for file in project/assets/*.freeze project/exports/master.wav; do
            cp "$file" backup
            # Flip actual data without changing the file size.
            byte=$(od -An -tu1 -j 256 -N 1 "$file")
            printf "\\$(printf '%03o' "$((byte ^ 128))")" | dd of="$file" bs=1 seek=256 conv=notrunc 2>/dev/null
            reject "$file"
            mv backup "$file"
        done
        check >/dev/null
    """)
    # The CLI supports either compact or pretty-printed JSON.
    obj, offset = json.JSONDecoder().raw_decode(result)
    if (obj.get("verified") is not True or obj["files"] != 1
            or obj["pcm_hash"] != receipt["outputs"][0]["pcm_hash"]
            or obj["project_hash"] != receipt["project_hash"]
            or result[offset:].count("Rejected ") != 3):
        raise ValueError(result)
    print(result, end="")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    parser.add_argument("project", type=Path)
    args = parser.parse_args()
    verify(args.cli, args.project)
