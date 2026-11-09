"""Verify no Rust function is named with a bare `check_`.

`guidelines/GENERAL.md` names a function for its contract: `is_`/`has_` return a
`bool`, `verify_` a `Result` that errors when the condition does not hold. A
`check_` hides which of those it does, or whether it panics. `src-external/`
and build outputs are not ours.

From the repo root: `python scripts/check_function_names.py`
"""

import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
BARE_CHECK = re.compile(r"\bfn check_\w*")


def main() -> int:
    found = []
    for path in (ROOT / "src").rglob("*.rs"):
        if "target" in path.parts:
            continue
        for number, line in enumerate(path.read_text(encoding="utf-8").split("\n"), 1):
            if BARE_CHECK.search(line):
                found.append((path.relative_to(ROOT).as_posix(), number, line.strip()))

    if found:
        print(f"{len(found)} function(s) named `check_`:", file=sys.stderr)
        for file, number, line in found:
            print(f"  {file}:{number}  {line}", file=sys.stderr)
        print(
            "\nName it for its contract: `is_`/`has_` for a bool, `verify_` for a Result.",
            file=sys.stderr,
        )
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
