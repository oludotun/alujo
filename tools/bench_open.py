"""Measure process start through the first project overview. Requires psutil."""
import argparse
import json
import subprocess
from agent_fixture import agent_env
import tempfile
from pathlib import Path
from time import perf_counter_ns

import psutil
from bench_mcp_edits import create_fixture


def measure(cli, project):
    env = agent_env(cli, project, "read")
    start = perf_counter_ns()
    with subprocess.Popen([cli, "mcp", project], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          text=True, encoding="utf8") as server:
        def send(method, params, request_id=None):
            msg = {"jsonrpc": "2.0", "method": method, "params": params}
            if request_id is not None:
                msg["id"] = request_id
            server.stdin.write(json.dumps(msg) + "\n")
            server.stdin.flush()
            if request_id is not None:
                return json.loads(server.stdout.readline())["result"]

        send("initialize", {"protocolVersion": "2025-11-25", "capabilities": {},
                            "clientInfo": {"name": "open-bench", "version": "1"}}, 1)
        send("notifications/initialized", {})
        reply = send("tools/call", {"name": "overview", "arguments": {}}, 2)
        overview = json.loads(reply["content"][0]["text"])
        elapsed_ms = (perf_counter_ns() - start) / 1e6
        assert not reply["isError"] and overview["revision"] == 1
        memory = psutil.Process(server.pid).memory_info()
        server.stdin.close()
        assert server.wait(timeout=30) == 0
    return {"open_ms": round(elapsed_ms, 3), "resident_bytes": memory.rss,
            "peak_resident_bytes": getattr(memory, "peak_wset", None)}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as folder:
        project = Path(folder) / "study"
        create_fixture(args.cli, project, 10_000)
        print(json.dumps([measure(args.cli, project) for _ in range(5)], indent=2))
