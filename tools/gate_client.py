"""Transport for blind Phase 1 trials. Send one tools/call envelope per line.

The project, binary and model identifier are fixed before a session. This client
does not generate, transform, fix or supplement any musical choices.
"""
import json
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
trial = sys.argv[1]
if trial not in {f"{model}{i}" for i in range(1, 6) for model in "ab"}:
    raise ValueError("Unknown trial")
area = ROOT / ("target/arranged" if "--arranged" in sys.argv else "target/trials")
folder = area / trial
exe = area / ("alujo.exe" if sys.platform == "win32" else "alujo")
if not folder.is_dir():
    raise ValueError("Trial not initialized")


def send(request):
    child.stdin.write(json.dumps({"jsonrpc": "2.0", **request}) + "\n")
    child.stdin.flush()
    if "id" in request:
        return json.loads(child.stdout.readline())


with subprocess.Popen([str(exe), "mcp", str(folder)], stdin=subprocess.PIPE,
                      stdout=subprocess.PIPE, text=True, encoding="utf8") as child:
    hello = send({"id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-11-25", "capabilities": {},
        "clientInfo": {"name": "trial", "version": "1"}}})
    assert "result" in hello, hello
    send({"method": "notifications/initialized"})
    for i, line in enumerate(sys.stdin, 2):
        if not line.strip():
            continue
        tool = json.loads(line)
        if tool == "list":
            result = send({"id": i, "method": "tools/list"})["result"]
        else:
            response = send({"id": i, "method": "tools/call", "params": tool})
            if "error" in response:
                result = response["error"]
            else:
                result = json.loads(response["result"]["content"][0]["text"])
        with (folder / "calls.jsonl").open("a", encoding="utf8") as log:
            log.write(json.dumps({"request": tool, "result": result}, separators=(",", ":")) + "\n")
        print(json.dumps(result, separators=(",", ":")), flush=True)
    child.stdin.close()
