"""Issue scoped credentials only for disposable test projects."""
import json
import os
from pathlib import Path
import subprocess


def agent_env(exe, project, level="direct", desktop=False):
    settings = Path(project).resolve().parent / "agent-settings"
    env = dict(os.environ, ALUJO_HOME=str(settings))
    cmd = [exe, "--access" if desktop else "access", project, "issue", level]
    grant = json.loads(subprocess.check_output(cmd if desktop else cmd + ["--json"], env=env))
    env["ALUJO_AGENT_TOKEN"] = grant["token"]
    return env
