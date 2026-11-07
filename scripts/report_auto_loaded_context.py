"""Report the size of what Claude Code loads into every session: `CLAUDE.md`, and the files it `@`-imports, recursively.

Everything there costs attention on every task, so it has a budget. Going over it calls for a decision - which entries are least needed everywhere and move to an area file, or whether the budget should grow - so this only reports, and never fails: `/learnings` and `/end-session-recap` run it and take that decision with the user.

From the repo root: `python scripts/report_auto_loaded_context.py`
"""

import pathlib
import re

ROOT = pathlib.Path(__file__).resolve().parents[1]
BUDGET_IN_BYTES = 50_000
IMPORT = re.compile(r"^@(\S+)\s*$", re.MULTILINE)
HEADING = re.compile(r"^#{2,3} .*$", re.MULTILINE)


def loaded_files(path, seen):
    if path in seen or not path.exists():
        return
    seen.append(path)
    for match in IMPORT.finditer(path.read_text(encoding="utf-8")):
        loaded_files((path.parent / match.group(1)).resolve(), seen)


def sections(path):
    text = path.read_text(encoding="utf-8")
    starts = [(match.start(), match.group(0)) for match in HEADING.finditer(text)]
    bounds = starts + [(len(text), None)]
    return [(heading, len(text[start:end].encode("utf-8"))) for (start, heading), (end, _) in zip(starts, bounds[1:])]


files = []
loaded_files(ROOT / "CLAUDE.md", files)
total = sum(path.stat().st_size for path in files)
for path in files:
    print(f"{path.stat().st_size:>7} bytes  {path.relative_to(ROOT).as_posix()}")
print(f"{total:>7} bytes  total, budget {BUDGET_IN_BYTES}")
if total > BUDGET_IN_BYTES:
    print(f"\nOVER BUDGET by {total - BUDGET_IN_BYTES} bytes. Biggest sections:")
    biggest = sorted(((size, f"{path.relative_to(ROOT).as_posix()} {heading}") for path in files for heading, size in sections(path)), reverse=True)
    for size, name in biggest[:8]:
        print(f"{size:>7} bytes  {name}")
