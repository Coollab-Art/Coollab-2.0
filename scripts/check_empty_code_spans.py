"""Refuse an empty inline code span (two adjacent backticks) in a Rust comment.

An identifier rename or a botched edit that drops the text between two backticks
leaves "needs no ``" behind, which still renders and reads as a sentence with a
hole in it. A ``` fence is not a span and is left alone.

From the repo root: `python scripts/check_empty_code_spans.py`
"""

import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
COMMENT = re.compile(r"^\s*//[/!]?(.*)$")
# Two backticks with no third on either side.
EMPTY_SPAN = re.compile(r"(?<!`)``(?!`)")


def rust_files():
    return (path for path in (ROOT / "src").rglob("*.rs") if "target" not in path.parts)


def main() -> int:
    found = []
    for path in rust_files():
        for number, line in enumerate(path.read_text(encoding="utf-8").split("\n"), 1):
            comment = COMMENT.match(line)
            if comment and EMPTY_SPAN.search(comment.group(1)):
                found.append((path.relative_to(ROOT).as_posix(), number, line.strip()))

    if found:
        print(f"{len(found)} empty inline code span(s) in comments:", file=sys.stderr)
        for file, number, line in found:
            print(f"  {file}:{number}  {line}", file=sys.stderr)
        print("\nPut back what the span named, or drop the backticks.", file=sys.stderr)
        return 1

    print("no empty inline code span in a comment")
    return 0


sys.exit(main())
