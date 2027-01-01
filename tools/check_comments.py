"""Exercise contextual feedback with a disposable project and no audio device."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def check(exe, tmp):
    song = tmp / "song"
    env = dict(os.environ, ALUJO_HOME=str(tmp / "settings"))
    env.pop("ALUJO_AGENT_TOKEN", None)

    def run(action, *args, path=song):
        result = subprocess.run([exe, action, path, *args, "--json"], env=env,
                                cwd=tmp, capture_output=True, timeout=60)
        assert result.returncode == 0, (action, result.stdout[:300], result.stderr[:300])
        return json.loads(result.stdout)

    def apply(*ops):
        run("apply", json.dumps(ops))

    def note():
        return next(c for c in run("comments", "--open")["items"] if c["id"] == "cmt_note")

    def export():
        result = run("export", "--verified")
        receipt = song / "receipt.json"
        assert run("verify", path=receipt)["verified"]
        out = result["outputs"][0]
        data = (song / out["provenance"]["file"]).read_bytes()
        assert b"Private feedback" not in data + receipt.read_bytes()
        return (song / out["file"]).read_bytes(), data

    run("new")
    apply({"op": "track.create", "id": "trk_a"},
          {"op": "content.create", "id": "cnt_a",
           "value": {"notes": {"not_a": {"at": 36000, "key": 61}}}},
          {"op": "clip.create", "id": "clp_a", "value": {"track": "trk_a", "content": "cnt_a"}})
    original = export()
    anchors = [{"kind": "note", "clip": "clp_a", "note": "not_a"},
               {"kind": "track", "track": "trk_a"}, {"kind": "bar", "bar": 2}]
    apply(*[{"op": "comment.create", "id": "cmt_" + a["kind"], "target": a,
             "text": "Private feedback"} for a in anchors])
    assert run("comments", "--open")["total"] == 3
    assert note()["location"]["tick"] == 36000
    assert original == export()
    apply({"op": "clip.split", "id": "clp_a", "new_id": "clp_b", "at": 36000},
          {"op": "clip.move", "id": "clp_b", "value": {"at": 80000}})
    assert note()["target"]["clip"] == "clp_b" and note()["at"] == 80000
    apply({"op": "clip.delete", "id": "clp_b"})
    assert note()["detached"] and note()["location"] is None
    run("undo")
    assert note()["at"] == 80000
    apply({"op": "comment.resolve", "id": "cmt_note"})
    assert run("comments", "--open")["total"] == 2 and run("comments")["total"] == 3

    # Equal audio hashes must not hide comment-only branch changes.
    audio_hash = run("replay")["project_hash"]
    run("branch", "create", "Notes")
    apply({"op": "comment.update", "id": "cmt_note", "text": "Recheck the timing"})
    run("branch", "switch", "Notes")
    apply({"op": "comment.reopen", "id": "cmt_note"})
    assert note()["text"] == "Private feedback"
    run("branch", "switch", "main")
    review = run("branch", "review", "Notes")
    assert review["unresolved"] == 0
    run("branch", "merge", "Notes", "--base", str(review["revision"]))
    assert note()["text"] == "Recheck the timing"
    assert run("replay")["project_hash"] == audio_hash

    # A note partly visible at the trim starts there. At its exact end the
    # first visible repetition belongs to the next cycle.
    apply({"op": "clip.update", "id": "clp_b",
           "value": {"offset": 50000, "loop_ticks": 61440, "length": 122880}})
    assert note()["at"] == 80000
    apply({"op": "clip.update", "id": "clp_b", "value": {"offset": 51360}})
    assert note()["at"] == 80000 + 61440 + 36000 - 51360
    print("Comment replay, navigation, undo, merge and byte-identical audio and provenance passed.")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        check(Path(sys.argv[1]).resolve(), Path(directory))
