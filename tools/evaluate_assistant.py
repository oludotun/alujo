"""Run the desktop assistant evaluation on new fixtures with an isolated grant registry."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
from datetime import datetime, timezone

ROOT = Path(__file__).resolve().parents[1]
CASES = ("inspect", "arrange", "unlink", "mix", "compare", "recover", "stale", "undo",
         "move", "duplicate", "timeline", "automation", "selection", "incomplete", "routing")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("scripted", "local", "openai", "anthropic", "google"))
    parser.add_argument("--case", choices=("all", *CASES), default="all")
    parser.add_argument("--out", required=True, type=Path, help="New directory under an existing parent")
    parser.add_argument("--model", help="Installed model ID or provider model name, never a key")
    parser.add_argument("--port", type=int, default=11434)
    parser.add_argument("--tokens", type=int, default=48000, help="Reserved token units per case")
    parser.add_argument("--micros", type=int, default=0, help="Cloud spending cap in micro-USD per case")
    parser.add_argument("--rate", type=int, default=0, help="Upper micro-USD per million tokens")
    opts = parser.parse_args()
    out = opts.out.absolute()
    if out.exists() or out.is_symlink() or not out.parent.is_dir():
        parser.error("Use a fresh output directory under an existing parent")
    if not 1 <= opts.tokens <= 2_000_000 or not 1 <= opts.port <= 65535:
        parser.error("Invalid token budget or port")
    if opts.mode == "scripted":
        if opts.model:
            parser.error("Scripted controls have no model")
    elif not opts.model or not sys.stdin.isatty() or not sys.stdout.isatty():
        parser.error("Provider trials require a model ID and interactive terminal for consent")
    if opts.mode in ("local", "scripted"):
        if opts.rate or opts.micros:
            parser.error("Cloud budgets do not apply to this mode")
    elif sys.platform != "win32" or not (0 < opts.micros < 2**64 and 0 < opts.rate < 2**64):
        parser.error("Cloud trials require Windows, --micros and --rate. Use the desktop key store.")
    if opts.micros:
        print("Maximum total micro-USD", opts.micros * (len(CASES) if opts.case == "all" else 1))
    commit = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    # Record source identity even for a locally modified evaluation suite.
    h = hashlib.sha256()
    for folder in ("crates", "desktop/src", "plugins/bridge"):
        for path in sorted((ROOT / folder).rglob("*.rs")):
            h.update(path.relative_to(ROOT).as_posix().encode() + b"\0")
            h.update(hashlib.sha256(path.read_bytes()).digest())
    env = os.environ.copy()
    env.pop("ALUJO_AGENT_TOKEN", None)
    env.update(ALUJO_EVAL_OUT=str(out), ALUJO_HOME=str(out / "settings"),
               ALUJO_EVAL_MODE=opts.mode, ALUJO_EVAL_MODEL=opts.model or "",
               ALUJO_EVAL_PORT=str(opts.port), ALUJO_EVAL_CASE=opts.case,
               ALUJO_EVAL_TOKENS=str(opts.tokens), ALUJO_EVAL_MICROS=str(opts.micros),
               ALUJO_EVAL_RATE=str(opts.rate), ALUJO_EVAL_BUILD=commit + "/" + h.hexdigest(),
               CARGO_TARGET_DIR=str(ROOT / "target" / "assistant-evaluation-build"))
    command = ["cargo", "test", "--locked", "--release", "--manifest-path",
               "desktop/Cargo.toml", "--lib", "--", "--exact", "assistant::evaluation::run_suite",
               "--ignored", "--nocapture", "--test-threads=1"]
    started = datetime.now(timezone.utc).isoformat()
    result = subprocess.run(command, cwd=ROOT, env=env, check=False)
    path = out / "scores.jsonl"
    if not path.is_file():
        raise SystemExit("Evaluation produced no score file")
    rows = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]
    expected = CASES if opts.case == "all" else (opts.case,)
    if [r["case"] for r in rows] != list(expected[:len(rows)]):
        raise SystemExit("Unexpected case order in results")
    summary = {"started_utc": started, "mode": opts.mode, "requested": list(expected),
               "outcomes": {r["case"]: r["status"] for r in rows},
               "unrun": list(expected[len(rows):]), "exit_code": result.returncode}
    with (out / "summary.json").open("x", encoding="utf8") as f:
        json.dump(summary, f, indent=2)
    print(json.dumps(summary, indent=2))
    return int(bool(result.returncode or summary["unrun"] or any(r["status"] != "passed" for r in rows)))


if __name__ == "__main__":
    sys.exit(main())
