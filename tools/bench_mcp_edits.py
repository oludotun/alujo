"""Time a warm stdio session including the journal flush and both JSON messages."""
import json
import math
import subprocess
from agent_fixture import agent_env
import tempfile
from pathlib import Path
from time import perf_counter_ns


def create_fixture(cli, project, notes):
    subprocess.run([cli, "new", project], check=True, stdout=subprocess.DEVNULL)
    ops = []
    for t in range(100):
        track, content = f"trk_{t}", f"cnt_{t}"
        items = [{"at": i * 3840, "length": 3840, "key": 60} for i in range(notes // 100)]
        ops.extend([
            {"op": "track.create", "id": track},
            {"op": "content.create", "id": content},
            {"op": "notes.write", "id": content, "notes": items, "length": len(items) * 3840},
            {"op": "clip.create", "id": f"clp_{t}", "value": {
                "track": track, "content": content, "length": len(items) * 3840}},
        ])
    subprocess.run([cli, "apply", project, "-"], input=json.dumps(ops), text=True,
                   check=True, stdout=subprocess.DEVNULL)


def run(cli, project, notes, count, width):
    create_fixture(cli, project, notes)
    with subprocess.Popen([cli, "mcp", project], env=agent_env(cli, project), stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          text=True, encoding="utf8") as server:
        def send(method, params, request_id=None):
            obj = {"jsonrpc": "2.0", "method": method, "params": params}
            if request_id is not None:
                obj["id"] = request_id
            server.stdin.write(json.dumps(obj) + "\n")
            server.stdin.flush()
            if request_id is not None:
                response = json.loads(server.stdout.readline())
                assert "result" in response, response
                return response["result"]

        send("initialize", {"protocolVersion": "2025-11-25", "capabilities": {},
                            "clientInfo": {"name": "edit-bench", "version": "1"}}, 1)
        send("notifications/initialized", {})
        result = send("tools/call", {"name": "overview", "arguments": {}}, 2)
        revision = json.loads(result["content"][0]["text"])["revision"]
        for name in ("track.update", "clip.move"):
            samples = []
            for i in range(count):
                if name == "track.update":
                    op = {"op": name, "id": "trk_0", "value": {"gain_db": -(i % 100 + 1) / 10}}
                else:
                    op = {"op": name, "id": "clp_0", "value": {"at": (i + 1) * 3840}}
                ops = [dict(op, id=op["id"][:-1] + str(t)) for t in range(width)]
                start = perf_counter_ns()
                reply = send("tools/call", {"name": "apply", "arguments": {
                    "base": revision, "ops": ops}}, revision + 2)
                value = json.loads(reply["content"][0]["text"])
                samples.append((perf_counter_ns() - start) / 1e6)
                revision += 1
                assert value["revision"] == revision and value["change_count"] == width, value
            first, slowest = samples[0], samples.index(max(samples)) + 1
            samples.sort()
            times = {f"p{q}": round(samples[math.ceil(count * q / 100) - 1], 3)
                     for q in [50, 95, 99, 100]}
            print(notes, name, count, "batches of", width, "ms", times, "first", round(first, 3), "slowest at", slowest, "over 20 ms", sum(t > 20 for t in samples),
                  flush=True)
        server.stdin.close()
        assert server.wait() == 0
    replay = subprocess.check_output([cli, "replay", project, "--json"])
    assert json.loads(replay)["project_hash"] == value["project_hash"]


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli")
    parser.add_argument("count", type=int, default=500, nargs="?")
    parser.add_argument("--width", type=int, choices=[1, 100], default=1)
    args = parser.parse_args()
    if args.count < 1:
        parser.error("count must be positive")
    with tempfile.TemporaryDirectory() as folder:
        for size in (10_000, 80_000):
            run(args.cli, Path(folder) / str(size), size, args.count, args.width)
