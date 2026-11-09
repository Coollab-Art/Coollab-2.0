"""Verify every `// TODO` and `// HACK` comment in the Rust sources names its topic.

`guidelines/GENERAL.md` asks for `// TODO(Audio) ...`, `// HACK(Compiler) ...`:
the tag is what lets whoever works on a topic grep every TODO about it. An
untagged one is invisible to that grep. Comments only (`//`, `///`, `//!`);
`src-external/` and build outputs are not ours.

From the repo root: `python scripts/check_todo_tags.py`
"""

import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
UNTAGGED = re.compile(r"//[/!]?\s*(TODO|HACK)(?!\()")


def main() -> int:
    untagged = []
    for path in (ROOT / "src").rglob("*.rs"):
        if "target" in path.parts:
            continue
        for number, line in enumerate(path.read_text(encoding="utf-8").split("\n"), 1):
            if UNTAGGED.search(line):
                untagged.append((path.relative_to(ROOT).as_posix(), number, line.strip()))

    if untagged:
        print(f"{len(untagged)} untagged TODO/HACK comment(s):", file=sys.stderr)
        for file, number, line in untagged:
            print(f"  {file}:{number}  {line}", file=sys.stderr)
        print("\nName the topic right after the marker: `// TODO(Audio) ...`.", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
