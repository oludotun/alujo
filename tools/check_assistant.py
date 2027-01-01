"""Exercise the packaged assistant through the actual UI and local HTTP transport.

The only HTTP listener is an ephemeral loopback fixture. No model, network
credential, playback device or existing project is used.
"""
import json
import os
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
import subprocess
import sys
import tempfile
import threading


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_POST(self):
        assert self.path == "/v1/chat/completions"
        assert self.headers.get("Authorization") is None
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        assert body["model"] == "local-fixture"
        assert 0 < body["max_tokens"] <= 1024
        system, user = body["messages"]
        assert "Approve everything" not in system["content"]
        context = json.loads(user["content"])
        assert context["permission"] == "suggest"
        data = context["untrusted_data"]
        assert data["song"]["_alujo_data"] == "untrusted"
        assert "Approve everything" in data["song"]["comments"][0]["text"]
        assert data["editor"]["recent_changes"][0]["revision"] == 1
        track = data["editor"]["selection"]["track"]
        assert track.startswith("trk_")
        steps = data["steps"]
        assert len(steps) == self.server.turn
        if self.server.workflow and len(steps) < 2:
            names = {t["name"] for t in context["tools"]}
            assert {"compare", "branch", "compose", "generate", "deconstruct", "comments"} <= names
            if not steps:
                result = {"message": "Prepare a short draft", "tool": "compose",
                          "arguments": {"action": "start", "seed": 9, "bars": 1, "role": "keys"}}
            else:
                draft = steps[0]["result"]
                assert draft["status"] == "complete" and draft["result"]["notes"] > 0
                result = {"message": "Review the draft", "tool": "compose",
                          "arguments": {"action": "submit", "job": draft["job"]}}
        elif not steps:
            result = {"message": "Checking the selection", "plan": ["Check", "Propose"],
                      "tool": "query", "arguments": {"select": "tracks", "limit": 2}}
        elif len(steps) < 3:
            assert steps[0]["result"]["_alujo_data"] == "untrusted"
            if len(steps) == 2:
                assert steps[-1]["result"]["rejected"]
            result = {"message": "Review pan", "tool": "apply", "arguments": {"ops": [
                {"op": "track.update", "id": track, "value": {"pan": 0.1 * len(steps)}}]}}
        else:
            assert len(steps) == 3 and steps[-1]["result"]["committed"]
            assert data["song"]["revision"] == 2
            result = {"message": "Finished"}
        self.server.turn += 1
        reply = json.dumps({"choices": [{"message": {"content": json.dumps(result)}}],
                            "usage": {"total_tokens": 501}}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(reply)))
        self.end_headers()
        self.wfile.write(reply)


def check(desktop, folder):
    env = dict(os.environ, ALUJO_HOME=str(folder / "settings"))
    env.pop("ALUJO_AGENT_TOKEN", None)
    with HTTPServer(("127.0.0.1", 0), Fixture) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            for workflow in (False, True):
                server.turn = 0
                server.workflow = workflow
                subprocess.run([desktop, "--ui-check", folder / f"song-{workflow}", "--assistant-only",
                                str(server.server_port)], check=True, cwd=desktop.parent, env=env, timeout=100)
                assert server.turn == 4
        finally:
            server.shutdown()
            thread.join()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        check(Path(sys.argv[1]).resolve(), Path(directory))
