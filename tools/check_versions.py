"""Release CLI integration check. Disposable audio, no playback device or network."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import wave


def check(exe, tmp):
    project = tmp / "song"
    env = dict(os.environ, ALUJO_HOME=str(tmp / "settings"))
    env.pop("ALUJO_AGENT_TOKEN", None)

    def run(action, *args, fail=False, root=project):
        result = subprocess.run([exe, action, root, *args, "--json"], env=env,
                                cwd=tmp, capture_output=True, timeout=60)
        if fail:
            assert result.returncode != 0, (action, args)
            return
        assert result.returncode == 0, (action, result.stdout[:300], result.stderr[:300])
        return json.loads(result.stdout)

    def edit(**fields):
        run("apply", json.dumps([{"op": "track.update", "id": track, "value": fields}]))

    def compare(kind, name):
        journal = project / "ops.jsonl"
        previous = journal.read_bytes()
        result = run("compare", kind, name)
        assert result["difference_lu"] <= 0.1 and max(result["true_peak_dbtp"]) <= -1
        assert journal.read_bytes() == previous
        print(kind, result)

    run("new")
    source = tmp / "pulses.wav"
    with wave.open(str(source), "wb") as audio:
        audio.setparams((2, 2, 48000, 0, "NONE", ""))
        audio.writeframes((bytes([0, 70, 0, 60]) * 23 + bytes(4 * 77)) * 960)
    track = run("import", source)["report"]["tracks"][0]
    bank = list((project / "assets").glob("*.wav"))
    assert len(bank) == 1
    run("snapshot", "save", "Original")
    run("branch", "create", "Quiet")
    edit(pan=0.2)
    run("branch", "switch", "Quiet")
    edit(gain_db=-12, pan=-0.2)
    compare("snapshot", "Original")
    compare("branch", "main")
    run("branch", "switch", "main")
    review = run("branch", "review", "Quiet")
    assert review["unresolved"] == 1
    assert review["conflicts"][0]["path"] == f"/tracks/{track}/pan"
    run("branch", "merge", "Quiet", fail=True)
    compare("merge", "Quiet")
    run("branch", "merge", "Quiet", "--resolve", "theirs", "--base", str(review["revision"]))
    merged = run("replay")
    run("snapshot", "recall", "Original", "--fields", "level", "--tracks", track)
    run("undo")
    assert run("replay")["project_hash"] == merged["project_hash"]
    # An incomplete final switch must not advance a branch head. Drop the
    # disposable checkpoint to exercise full replay of the preceding history.
    prior = run("branch", "list")
    before = (project / "ops.jsonl").read_bytes()
    other = tmp / "switched"
    shutil.copytree(project, other)
    run("branch", "switch", "Quiet", root=other)
    full = (other / "ops.jsonl").read_bytes()
    assert full.startswith(before)
    delta = len(full) - len(before)
    for cut in (1, delta // 2, delta - 1):
        copy = tmp / f"interrupted-{cut}"
        shutil.copytree(other, copy)
        (copy / "project.json").unlink(missing_ok=True)
        (copy / "ops.jsonl").write_bytes(full[:len(before) + cut])
        assert run("branch", "list", root=copy) == prior
        assert run("replay", root=copy)["project_hash"] == merged["project_hash"]
    run("branch", "discard", "Quiet")
    result = run("export", "--verified")
    assert result["provenance"]["file"]
    assert list((project / "assets").glob("*.wav")) == bank
    assert run("branch", "list")["active"] == "main"
    assert run("provenance")["clips"]
    print("Versions, shared media, read-only comparison, replay and disclosed export passed.")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        check(Path(sys.argv[1]).resolve(), Path(directory))
