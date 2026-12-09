"""Refuse a feedback endpoint whose body limit differs from the editor's.

The editor leaves a bug report's project out when the body would pass the
endpoint's limit; with a lower limit on the endpoint, the report is refused
whole instead. Each side spells it `MAX_BODY_BYTES`, as a product of integers.

From the repo root: `python scripts/check_feedback_body_limit.py`
"""

import math
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
SIDES = {
    "src/apps/editor/src/feedback/send.rs": re.compile(r"const MAX_BODY_BYTES: usize = ([\d_ *]+);"),
    "website/functions/api/feedback.js": re.compile(r"const MAX_BODY_BYTES = ([\d_ *]+)\n"),
}


def limit(path: str, pattern: re.Pattern) -> int | None:
    found = pattern.search((ROOT / path).read_text(encoding="utf-8"))
    if found is None:
        return None
    return math.prod(int(factor.replace("_", "")) for factor in found.group(1).split("*"))


def main() -> int:
    limits = {path: limit(path, pattern) for path, pattern in SIDES.items()}
    if None in limits.values() or len(set(limits.values())) != 1:
        print("The feedback body limits disagree, or one was not found:", file=sys.stderr)
        for path, value in limits.items():
            print(f"  {path}: {value}", file=sys.stderr)
        print("\nMake both `MAX_BODY_BYTES` the same product of integers.", file=sys.stderr)
        return 1
    print(f"the editor and the endpoint agree on {next(iter(limits.values()))} bytes")
    return 0


sys.exit(main())
