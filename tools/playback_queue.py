"""Windows playback verification queue. Run a frozen copy beside plan.json.

--install registers the current user's sign-in command. --run starts now.
Only completed attempts advance the queue. Never append to a partial trial.
"""
import argparse
import csv
import ctypes
import hashlib
import io
import json
import os
import subprocess
import sys
import time
import traceback
from contextlib import contextmanager
from datetime import datetime
from pathlib import Path

ROOT = Path(__file__).resolve().parent
STAGES = ("idle", "load", "latency")
SECONDS = 28800
ENDPOINT = "Speakers (Realtek(R) Audio)"
MATRIX = [("exclusive", 128), ("exclusive", 256), ("exclusive", 512), ("shared", 128)]
RUN_KEY = r"Software\Microsoft\Windows\CurrentVersion\Run"
RUN_NAME = "AlujoPlaybackQueue"


def now():
    return datetime.now().astimezone().isoformat(timespec="seconds")


def check(ok, reason):
    if not ok:
        raise RuntimeError(reason)


def read(path):
    return json.loads(path.read_text(encoding="utf-8-sig"))


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def save(path, data):
    tmp = path.with_suffix(path.suffix + ".tmp")
    with tmp.open("w", encoding="utf-8") as f:
        json.dump(data, f, indent=2, ensure_ascii=False)
        f.write("\n")
        f.flush()
        os.fsync(f.fileno())
    for attempt in range(10):
        try:
            tmp.replace(path)
            return
        except PermissionError:
            if attempt == 9:
                raise
            time.sleep(0.1)


def status(stage, **details):
    updated = now()
    try:
        save(ROOT / "status.json", dict(time=updated, pid=os.getpid(), stage=stage, **details))
    except OSError:
        # A viewer can hold the old file open on Windows. The next tick
        # retries. Only raw evidence and completion records gate progress.
        pass
    # A reader holding a dashboard open must not stop a trial.
    try:
        report = ["# Alujo playback queue", "", f"Updated {updated} · {stage}", ""]
        if "reason" in details:
            report.extend([details["reason"], ""])
        for mode in STAGES:
            report.extend(["## " + mode.title(), ""])
            folders = sorted(ROOT.glob(f"{mode}-*"))
            if not folders:
                report.append("Queued")
            for folder in folders:
                done = folder / "complete.json"
                if done.exists():
                    result = read(done)
                    if mode == "latency":
                        note = f"{result['edits']} edits · strict pass {result['passed']}"
                    else:
                        f = result["final"]
                        note = (f"{f['duration_s']:.1f} s · {f['dropouts']} dropouts · "
                                f"continuity {result['continuity']} · 128-frame period {result['period128']}")
                    report.append(f"- [{folder.name}]({folder.name}/complete.json) completed · {note}")
                elif folder.name == details.get("attempt"):
                    f = details.get("latest") or {}
                    note = (f"{f['duration_s']:.1f} / {SECONDS} s · {f['dropouts']} dropouts · "
                            f"{f['gap_frames']} missing frames" if f else details.get("batch", "Starting"))
                    report.append(f"- {folder.name} · {note}")
                else:
                    report.append(f"- {folder.name} incomplete · excluded")
            report.append("")
        tmp = ROOT / "REPORT.tmp"
        tmp.write_text("\n".join(report), encoding="utf-8")
        tmp.replace(ROOT / "REPORT.md")
    except (OSError, ValueError, KeyError):
        pass


def register(enable):
    import winreg
    python = Path(sys.executable).with_name("pythonw.exe")
    check(python.is_file(), "Windowless Python required")
    command = f'"{python}" -I -B "{Path(__file__).resolve()}" --login'
    check(len(command) < 260, "Sign-in command too long")
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER, RUN_KEY, 0,
                        winreg.KEY_QUERY_VALUE | winreg.KEY_SET_VALUE) as key:
        try:
            current = winreg.QueryValueEx(key, RUN_NAME)[0]
        except FileNotFoundError:
            current = None
        if enable:
            check(current in (None, command), "Another queue already owns sign-in")
            winreg.SetValueEx(key, RUN_NAME, 0, winreg.REG_SZ, command)
        elif current == command:
            winreg.DeleteValue(key, RUN_NAME)


@contextmanager
def ownership():
    import msvcrt
    with (ROOT / "queue.lock").open("a+b") as f:
        f.seek(0)
        try:
            msvcrt.locking(f.fileno(), msvcrt.LK_NBLCK, 1)
        except OSError:
            yield False
            return
        # File close releases the byte lock, including after a reboot.
        yield True


def verify_inputs():
    plan = read(ROOT / "plan.json")
    check(plan["seconds"] == SECONDS, "Both trials require eight hours")
    for name in ("soak.exe", "alujo-desktop.exe", "eight/ops.jsonl", "fifty/ops.jsonl",
                 "src/tools/check_live_edits.py", "src/tools/agent_fixture.py", "playback_queue.py"):
        check(digest(ROOT / name) == plan["files"][name], f"Input changed: {name}")
    return plan


def last_reading(folder):
    path = folder / "progress.jsonl"
    with path.open("rb") as f:
        f.seek(max(0, f.seek(0, 2) - 65536))
        lines = f.read().splitlines()
    for line in reversed(lines):
        try:
            return json.loads(line)
        except ValueError:
            continue
    return {}


def validate_soak(mode, final, exit_code):
    check(final.get("final") is True and final.get("muted") is True
          and final["duration_s"] >= SECONDS and final["frames"] >= SECONDS * 48000
          and final["rate"] == 48000 and final["requested_frames"] == 128
          and final["tracks"] == 50 and final["shared_event_output"] is True
          and ENDPOINT in final["driver"]
          and final["cpu_burst_workers"] == (16 if mode == "load" else 0),
          f"Incomplete or mismatched {mode} trial")
    # A measured dropout failure still counts as a completed trial.
    return dict(continuity=exit_code in (0, 2) and all(final[k] == 0 for k in (
        "dropouts", "gap_frames", "disk_dropouts", "driver_errors", "underruns",
        "missed", "callback_allocations", "dsp_allocations")),
        period128=final["observed_buffers"] == [128, 128])


def ready():
    import psutil
    check(not (ROOT / "HOLD").exists(), "Queue held")
    check(not any((p.info["name"] or "").lower() in ("soak.exe", "alujo-desktop.exe")
                  for p in psutil.process_iter(["name"])), "Playback process already active")


def child_env():
    return dict({k: v for k, v in os.environ.items() if not k.startswith("ALUJO_")},
                PYTHONUTF8="1", PYTHONDONTWRITEBYTECODE="1")


def soak(folder, mode):
    import psutil
    args = [ROOT / "soak.exe", str(SECONDS)]
    if mode == "load":
        args.append("--contend")
    with (folder / "progress.jsonl").open("xb") as progress, \
            (folder / "diagnostics.log").open("xb") as errors, \
            (folder / "cpu.csv").open("x", encoding="ascii") as cpu:
        psutil.cpu_percent()
        with subprocess.Popen(args, cwd=folder, env=child_env(), stdin=subprocess.DEVNULL,
                              stdout=progress, stderr=errors, creationflags=subprocess.CREATE_NO_WINDOW) as proc:
            status(mode, attempt=folder.name, worker=proc.pid, seconds=SECONDS)
            deadline = time.monotonic() + SECONDS + 180
            while True:
                if time.monotonic() > deadline:
                    proc.kill()
                    raise RuntimeError("Soak exceeded its time limit")
                try:
                    proc.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    pass
                cpu.write(f"{now()},{psutil.cpu_percent()}\n")
                cpu.flush()
                if proc.returncode is not None:
                    break
                latest = last_reading(folder)
                status(mode, attempt=folder.name, worker=proc.pid, seconds=SECONDS, latest=latest)
    code = proc.returncode
    (folder / "exit-code.txt").write_text(str(code), encoding="ascii")
    final = last_reading(folder)
    return dict(exit=code, final=final, **validate_soak(mode, final, code))


def measure(folder, mode, size):
    name = mode + str(size)
    summary = folder / (name + ".json")
    args = [Path(sys.executable).with_name("python.exe"), "-B",
            ROOT / "src/tools/check_live_edits.py", ROOT / "alujo-desktop.exe",
            ROOT / "eight", ROOT / "fifty", "--repeat", "2", "--edits", "12",
            "--frames", str(size), "--summary", summary]
    if mode == "exclusive":
        args.extend(["--exclusive", ENDPOINT])
    path = folder / (name + ".jsonl")
    with path.open("xb") as out, (folder / (name + ".err")).open("xb") as err:
        with subprocess.Popen(args, cwd=ROOT / "src", env=child_env(), stdin=subprocess.DEVNULL,
                              stdout=out, stderr=err, creationflags=subprocess.CREATE_NO_WINDOW) as proc:
            code = wait_for_edits(proc)
    (folder / (name + ".exit")).write_text(str(code), encoding="ascii")
    return read_batch(folder, mode, size)


def wait_for_edits(proc):
    try:
        return proc.wait(timeout=600)
    except subprocess.TimeoutExpired:
        # Stop only the disposable trial's own process tree.
        import psutil
        try:
            children = psutil.Process(proc.pid).children(recursive=True)
        except psutil.NoSuchProcess:
            children = []
        proc.kill()
        for child in children:
            try:
                child.kill()
            except psutil.NoSuchProcess:
                pass
        raise


def read_batch(folder, mode, size):
    name = mode + str(size)
    path = folder / (name + ".jsonl")
    summary = folder / (name + ".json")
    code = int((folder / (name + ".exit")).read_text(encoding="ascii"))
    results = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]
    return score(mode, size, code, read(summary), results)


def score(mode, size, code, report, results):
    check(report["edits"] == 48 and len(results) == 4 and not report["errors"], "Incomplete edit batch")
    ok = code == 0 and report["budget"] == "pass"
    rows = []
    for i, result in enumerate(results):
        s = result["summary"]
        check(s["rate"] == 48000 and s["volume"] == 0 and s["tracks"] == (8, 50)[i % 2]
              and len(result["edits"]) == 12 and s["requested_frames"] == size
              and (s["device"] == "WASAPI exclusive · " + ENDPOINT if mode == "exclusive"
                   else s["shared_event_output"] is True and ENDPOINT in s["device"]), "Wrong edit trial")
        ok &= all(s.get(k) == 0 for k in ("dropouts", "gap_frames", "missed", "driver_errors",
                                         "allocations", "dsp_allocations"))
        for j, row in enumerate(result["edits"]):
            ms = row.get("request_to_output_ms")
            ok &= (isinstance(ms, (float, int)) and 0 <= ms < 50
                   and row.get("dispatch_wait_ms") is not None
                   and row.get("dispatch_to_submit_ms") is not None
                   and row["kind"] == ("gain", "mute", "note")[j % 3])
            rows.append(dict(mode=mode, requested=size, min_transfer=s["min_buffer"],
                             max_transfer=s["max_buffer"], run=i+1, tracks=s["tracks"], edit=j+1, **row))
    return rows, dict(passed=ok, exit=code, timings=report.get("request_to_output_ms"))


def latency(folder):
    rows, batches = [], {}
    for mode, size in MATRIX:
        name = mode + str(size)
        ready()
        verify_inputs()
        status("latency", attempt=folder.name, batch=name, measured=len(rows))
        edits, batches[name] = measure(folder, mode, size)
        rows.extend(edits)
        time.sleep(3)
    data, result = edit_report(rows, batches)
    with (folder / "edits.csv").open("xb") as f:
        f.write(data)
    return result


def edit_report(rows, batches):
    check(len(rows) == 192, "Expected 192 edits")
    f = io.StringIO(newline="")
    writer = csv.DictWriter(f, fieldnames=list(rows[0]))
    writer.writeheader()
    writer.writerows(rows)
    return f.getvalue().encode("utf-8"), dict(
        edits=len(rows), passed=all(b["passed"] for b in batches.values()), batches=batches)


def validate_edits(folder):
    rows, batches = [], {}
    for mode, size in MATRIX:
        edits, batches[mode + str(size)] = read_batch(folder, mode, size)
        rows.extend(edits)
    data, result = edit_report(rows, batches)
    check((folder / "edits.csv").read_bytes() == data, "Edit CSV differs from raw trials")
    return result


def evidence(folder):
    return {p.name: digest(p) for p in sorted(folder.iterdir())
            if p.is_file() and p.name != "complete.json" and not p.name.endswith(".tmp")}


def committed(mode, previous=None):
    markers = list(ROOT.glob(f"{mode}-*/complete.json"))
    check(len(markers) <= 1, f"Multiple completions for {mode}")
    if not markers:
        return None
    folder = markers[0].parent
    result = read(markers[0])
    check(result["attempt"] == folder.name and result["mode"] == mode
          and result["plan"] == digest(ROOT / "plan.json")
          and result["files"] == evidence(folder), f"Evidence changed for {mode}")
    start = read(folder / "start.json")
    check(start["previous"] == previous and all(result[k] == v for k, v in start.items()),
          "Attempt belongs to a different predecessor")
    if mode != "latency":
        final = last_reading(folder)
        code = int((folder / "exit-code.txt").read_text(encoding="ascii"))
        expected = dict(final=final, exit=code, **validate_soak(mode, final, code))
    else:
        expected = validate_edits(folder)
    check(all(result[k] == v for k, v in expected.items()), f"Wrong {mode} result")
    return result


def prefix():
    results = {}
    previous = None
    for i, mode in enumerate(STAGES):
        if len(results) != i:
            check(not any(ROOT.glob(f"{mode}-*/complete.json")), "Orphaned downstream result")
            continue
        result = committed(mode, previous)
        if result:
            results[mode] = result
            previous = digest(ROOT / result["attempt"] / "complete.json")
    if "load" in results:
        check(results["idle"]["final"]["driver"] == results["load"]["final"]["driver"],
              "Endpoint changed between trials")
    return results, previous


def attempt(mode, previous=None):
    n = 1
    while True:
        folder = ROOT / f"{mode}-{n:03}"
        try:
            folder.mkdir()
            break
        except FileExistsError:
            n += 1
    start = dict(mode=mode, attempt=folder.name, start=now(), plan=digest(ROOT / "plan.json"), previous=previous)
    save(folder / "start.json", start)
    status(mode, attempt=folder.name, start=start["start"])
    result = latency(folder) if mode == "latency" else soak(folder, mode)
    verify_inputs()
    prior, current = prefix()
    check(current == previous and STAGES[len(prior)] == mode, "Predecessor changed during trial")
    save(folder / "complete.json", dict(**start, **result, end=now(), files=evidence(folder)))


def run_queue():
    while True:
        verify_inputs()
        results, previous = prefix()
        save(ROOT / "results.json", results)
        if len(results) == len(STAGES):
            break
        ready()
        attempt(STAGES[len(results)], previous)
    status("complete", continuity=all(results[m]["continuity"] for m in ("idle", "load")),
           period128=all(results[m]["period128"] for m in ("idle", "load")),
           edits=results["latency"]["edits"], latency_passed=results["latency"]["passed"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_mutually_exclusive_group(required=True)
    for name in ("install", "run", "login", "uninstall"):
        commands.add_argument("--" + name, action="store_true")
    args = parser.parse_args()
    if args.uninstall:
        register(False)
        return
    if args.install:
        subprocess.run([Path(sys.executable).with_name("python.exe"), "-I", "-B",
                        "-c", "import psutil, sys; sys.exit(sys.version_info < (3,11))"], check=True)
        verify_inputs()
        register(True)
        return
    with ownership() as owner:
        if not owner:
            return
        awake = ctypes.WinDLL("kernel32").SetThreadExecutionState
        try:
            check(awake(0x80000001), "Could not hold the system awake")
            if args.login:
                status("waiting for audio after sign-in")
                time.sleep(60)
            run_queue()
            register(False)
        except Exception as exc:
            with (ROOT / "errors.log").open("a", encoding="utf-8") as f:
                print(now(), file=f)
                traceback.print_exc(file=f)
            status("blocked", reason=str(exc))
            raise
        finally:
            awake(0x80000000)


if __name__ == "__main__":
    main()
