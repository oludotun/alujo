"""Checks that the phase specs agree with the feature catalogue and the plan.

Run from anywhere: python docs/spec/check_spec.py
"""
import re
import sys
from pathlib import Path

SPEC = Path(__file__).resolve().parent
DOCS = SPEC.parent
FEATURE = re.compile(r"\b(?:TP|AR|MI|SE|MX|RE|IN|FX|PL|BR|IO|AI|SR|UX)-\d+\b")

errors = []

catalogue = {}
for line in (DOCS / "01-research-and-features.md").read_text(encoding="utf-8").splitlines():
    cells = [c.strip() for c in line.strip().strip("|").split("|")]
    if len(cells) == 4 and FEATURE.fullmatch(cells[0]):
        catalogue[cells[0]] = int(cells[3])

plan = (DOCS / "02-implementation-plan.md").read_text(encoding="utf-8")
plan_lines = {
    int(m[1]): int(m[2].replace(",", "")) / 1000
    for m in re.finditer(r"^\| (\d+) \| ([\d,]+) \|", plan, re.M)
}

tasks = {}
total = 0.0
for phase in range(11):
    text = (SPEC / f"phase-{phase:02}.md").read_text(encoding="utf-8")
    listed = set()
    header = re.search(r"^\*\*Features:\*\*(.*)$", text, re.M)
    if header:
        listed = set(FEATURE.findall(header[1]))
    expected = {f for f, p in catalogue.items() if p == phase}
    if listed != expected:
        errors.append(f"phase {phase}: header differs from catalogue: {sorted(listed ^ expected)}")

    covered, klines = set(), 0.0
    for line in text.splitlines():
        if not re.match(r"\| P\d+-\d+ \|", line):
            continue
        cells = [c.strip() for c in line.strip().strip("|").split("|")]
        if len(cells) != 6:
            errors.append(f"{cells[0]}: expected 6 columns, found {len(cells)}")
            continue
        task, what, features, needs, size, done = cells
        if task in tasks:
            errors.append(f"{task}: duplicate")
        if not done:
            errors.append(f"{task}: no completion check")
        tasks[task] = re.findall(r"P\d+-\d+", needs)
        covered |= set(FEATURE.findall(features))
        klines += float(size)
    if covered != expected:
        errors.append(f"phase {phase}: tasks differ from catalogue: {sorted(covered ^ expected)}")
    if phase in plan_lines and abs(klines - plan_lines[phase]) > 0.05:
        errors.append(f"phase {phase}: tasks total {klines:.1f}k lines, plan says {plan_lines[phase]:.1f}k")
    total += klines
    count = sum(t.startswith(f"P{phase}-") for t in tasks)
    print(f"phase {phase:2}: {count:3} tasks, {len(expected):2} features, {klines:5.1f}k lines")

for task, needs in tasks.items():
    for need in needs:
        if need not in tasks:
            errors.append(f"{task}: needs unknown task {need}")

state = {}


def visit(task):
    if state.get(task) == 1:
        errors.append(f"{task}: dependency cycle")
        return
    if state.get(task) == 2 or task not in tasks:
        return
    state[task] = 1
    for need in tasks[task]:
        visit(need)
    state[task] = 2


for task in tasks:
    visit(task)

print(f"total: {len(tasks)} tasks, {len(catalogue)} features, {total:.1f}k lines")
for error in errors:
    print("ERROR", error)
sys.exit(bool(errors))
