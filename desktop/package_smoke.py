"""Verify a just-built archive in a disposable location via its own engine."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

from package import BASE, EXE, SYSTEM


def smoke():
    fixture = Path(sys.argv[1]).resolve(strict=True)
    digest = max((BASE / "target/packages").glob(f"*{SYSTEM}*.sha256"),
                 key=lambda path: path.stat().st_mtime_ns)
    archive = digest.with_suffix("")
    assert hashlib.sha256(archive.read_bytes()).hexdigest() == digest.read_text().split()[0]
    with tempfile.TemporaryDirectory() as td:
        if SYSTEM == "macOS":
            subprocess.run(["ditto", "-x", "-k", archive, td], check=True)
            executable = Path(td) / "Alujo.app/Contents/MacOS/Alujo"
        else:
            shutil.unpack_archive(archive, td)
            executable = Path(td) / "Alujo" / ("Alujo" + EXE)
        helper = executable.with_name("alujo-plugin-host" + EXE)
        assert helper.is_file(), "Missing isolated plugin helper"
        env = os.environ.copy()
        env["ALUJO_HOME"] = str(Path(td) / "Settings")
        grant = json.loads(subprocess.check_output(
            [executable, "--access", fixture, "issue", "read"], cwd=td, env=env))
        client_env = dict(env, ALUJO_AGENT_TOKEN=grant["token"])
        with subprocess.Popen([executable, "--engine", fixture], cwd=td, env=env) as engine:
            for _ in range(30):
                if engine.poll() is not None:
                    raise RuntimeError("Engine exited before handshake")
                result = subprocess.run(
                    [executable, "--connect", fixture], cwd=td, env=client_env,
                    input='{"method":"summary"}\n', text=True, capture_output=True, timeout=30,
                )
                if result.returncode == 0:
                    break
                time.sleep(0.2)
            else:
                raise RuntimeError(result.stderr)
            if engine.wait(timeout=20):
                raise RuntimeError("Engine did not shut down cleanly")
        reply = json.loads(result.stdout)
        if not reply.get("result"):
            raise RuntimeError(reply)
        print("Packaged client and engine opened a native project.")


if __name__ == "__main__":
    smoke()
