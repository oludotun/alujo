"""Exercise the packaged P5-08 CLI on a disposable score, without playback."""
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

    def run(*args, error=None):
        result = subprocess.run([exe, *args, "--json"], env=env, cwd=tmp,
                                capture_output=True, timeout=60)
        assert (result.returncode != 0) == bool(error), (result.stdout[:300], result.stderr[:300])
        value = json.loads(result.stdout)
        if error:
            assert value["code"] == error
        return value

    catalog = run("theory", "list")
    assert [len(catalog[k]) for k in ("scales", "chords", "ranges")] == [20, 30, 25]
    assert run("theory", "range", "bass guitar")["low"] == 28
    assert run("theory", "scale", "2", "Dorian")["pitch_classes"] == [2, 4, 5, 7, 9, 11, 0]
    assert run("theory", "chord", "11", "minor 7")["pitch_classes"] == [11, 2, 6, 9]
    assert run("theory", "identify", "67,72,64")["matches"][0]["inversion"] == 1
    voices = run("theory", "voice", "0", "major", "keys", "--bass", "4", "--from", "52,55,60")
    assert voices["movement"] == 0 and voices["pitches"] == [52, 55, 60]
    run("theory", "voice", "0", "major", "keys", "--voices", "2", error="E_RANGE")
    run("theory", "identify", "60,128", error="E_SCHEMA")
    run("theory", "chord", "12", "m", error="E_SCHEMA")
    run("theory", "scale", "0", "unknown", error="E_SCHEMA")
    run("new", song)
    run("apply", song, json.dumps([
        {"op": "key.write", "value": [{"at": 0, "tonic": 0, "scale": "dorian"}]},
        {"op": "chord.write", "value": [{"at": 0, "root": 0, "quality": "minor"}]},
        {"op": "track.create", "id": "trk_a", "value": {"role": "violin"}},
        {"op": "content.create", "id": "cnt_a", "value": {"notes": {
            "not_a": {"key": 48}, "not_b": {"key": 63}, "not_c": {"key": 67}}}},
        {"op": "clip.create", "id": "clp_a", "value": {"track": "trk_a", "content": "cnt_a"}},
    ]))
    before = (song / "ops.jsonl").read_bytes()
    report = run("analyze", song, "--harmony")
    assert report["notes"]["key_fit"] == report["harmony"]["chord_fit"] == 1
    assert report["harmony"]["out_of_range"] == 1
    assert report["findings"][0]["suggested_octave_pitch"] == 60
    assert report["harmony"]["bars"][0]["matches"][0]["quality"] == "minor"
    assert "master" not in report
    assert run("analyze", song)["harmony"] == report["harmony"]
    run("analyze", song, "--production", "--harmony", error="E_SCHEMA")
    assert (song / "ops.jsonl").read_bytes() == before
    print("Theory CLI passed. Score-only and full analysis agree. The journal is unchanged.")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        check(Path(sys.argv[1]).resolve(), Path(directory))
