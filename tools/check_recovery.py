"""Kill only our child editor at a seeded delay after a durable acknowledgement."""
import json
from pathlib import Path
import random
import subprocess
from agent_fixture import agent_env
import sys
import tempfile
import time

exe = Path(sys.argv[1]).resolve()
runs = int(sys.argv[2]) if len(sys.argv) > 2 else 1000
rng = random.Random(1375)


def call(child, request_id, method, params):
    msg = dict(jsonrpc="2.0", id=request_id, method=method, params=params)
    child.stdin.write(json.dumps(msg) + "\n")
    child.stdin.flush()


def apply(child, revision):
    call(child, revision + 1, "tools/call", dict(name="apply", arguments={
        "base": revision - 1, "ops": [{"op": "project.set", "value": {"name": str(revision)}}]}))


def check(directory):
    subprocess.run([exe, "new", directory], check=True, stdout=subprocess.DEVNULL)
    with subprocess.Popen([exe, "mcp", directory], env=agent_env(exe, directory), text=True, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE) as child:
        call(child, 1, "initialize", {"protocolVersion": "2025-11-25", "capabilities": {},
                                      "clientInfo": {"name": "crash-test", "version": "1"}})
        assert "result" in json.loads(child.stdout.readline())
        child.stdin.write('{"jsonrpc":"2.0","method":"notifications/initialized"}\n')
        apply(child, 1)
        confirmed = json.loads(json.loads(child.stdout.readline())["result"]["content"][0]["text"])
        assert confirmed["revision"] == 1
        apply(child, 2)
        time.sleep(rng.uniform(0, 0.003))
        assert child.poll() is None
        child.kill()
        output, _ = child.communicate()
    acknowledged = 1
    if output.endswith("\n"):
        second = json.loads(json.loads(output)["result"]["content"][0]["text"])
        assert second["revision"] == 2
        acknowledged = 2
    replay = json.loads(subprocess.check_output([exe, "replay", directory, "--json"]))
    snapshot = json.loads((directory / "project.json").read_text(encoding="utf8"))
    assert acknowledged <= replay["revision"] <= 2
    assert snapshot["project"]["name"] == str(replay["revision"])
    assert json.loads((directory / "ops.jsonl").read_bytes().splitlines()[1])["hash"] == confirmed["project_hash"]
    return acknowledged, replay["revision"]


counts = {}
for j in range(runs):
    with tempfile.TemporaryDirectory() as tmp:
        key = check(Path(tmp) / "song")
    counts[key] = counts.get(key, 0) + 1
    if (j + 1) % 100 == 0 or j + 1 == runs:
        print(j + 1, "kills (acknowledged, recovered)", counts, flush=True)
