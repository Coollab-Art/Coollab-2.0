"""Verify every `#[instrument]` in the Rust sources has `skip_all`.

A timing scope's fields go to the trace (`guidelines/profiling.md`): without
`skip_all`, `#[instrument]` formats every argument with `Debug` while a
recording keeps a trace, which slows down what it measures and can put a
user's paths in a performance report. Fields a scope needs are named
with `fields(..)`. `src-external/` and build outputs are not ours.

From the repo root: `python scripts/check_instrument_skip_all.py`
"""

import os
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
ATTRIBUTE_START = re.compile(r"#\[(tracing::)?instrument\b")


def attribute_text(source: str, start: int) -> str:
    """The attribute from its `#[` to its matching `]`."""
    depth = 0
    for index in range(start + 1, len(source)):
        if source[index] == "[":
            depth += 1
        elif source[index] == "]":
            depth -= 1
            if depth == 0:
                return source[start : index + 1]
    return source[start:]


def rust_files():
    """Our Rust sources, without descending into build outputs."""
    for folder, subfolders, files in os.walk(ROOT / "src"):
        subfolders[:] = [name for name in subfolders if name != "target"]
        for name in files:
            if name.endswith(".rs"):
                yield pathlib.Path(folder) / name


def main() -> int:
    missing = []
    for path in rust_files():
        source = path.read_text(encoding="utf-8")
        for match in ATTRIBUTE_START.finditer(source):
            line_start = source.rfind("\n", 0, match.start()) + 1
            if source[line_start : match.start()].lstrip().startswith("//"):
                continue  # a comment naming the attribute
            if "skip_all" not in attribute_text(source, match.start()):
                line = source.count("\n", 0, match.start()) + 1
                missing.append(f"{path.relative_to(ROOT).as_posix()}:{line}")

    if missing:
        print(f"{len(missing)} `#[instrument]` without `skip_all`:", file=sys.stderr)
        for location in missing:
            print(f"  {location}", file=sys.stderr)
        print("\nAdd `skip_all`, and name the fields the scope needs with `fields(..)`.", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
