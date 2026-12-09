"""Refuse a feedback endpoint whose limits differ from the editor's.

The editor leaves a bug report's project out when the body would pass the
endpoint's limit, and refuses a message or an email the endpoint would refuse;
with a different limit on either side, the endpoint refuses the report whole
instead. Each limit has the same name on each side, as a product of integers.

From the repo root: `python scripts/check_feedback_limits.py`
"""

import math
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
ENDPOINT = "website/functions/api/feedback.js"
# Each limit, and the editor file holding it.
LIMITS = {
    "MAX_BODY_BYTES": "src/apps/editor/src/feedback/send.rs",
    "MAX_MESSAGE_CHARS": "src/apps/editor/src/feedback/mod.rs",
    "MAX_EMAIL_CHARS": "src/apps/editor/src/feedback/mod.rs",
}


def limit(path: str, pattern: str) -> int | None:
    found = re.search(pattern, (ROOT / path).read_text(encoding="utf-8"))
    if found is None:
        return None
    return math.prod(int(factor.replace("_", "")) for factor in found.group(1).split("*"))


def main() -> int:
    failed = False
    for name, editor in LIMITS.items():
        values = {
            editor: limit(editor, rf"const {name}: usize = ([\d_ *]+);"),
            ENDPOINT: limit(ENDPOINT, rf"const {name} = ([\d_ *]+)\n"),
        }
        if None in values.values() or len(set(values.values())) != 1:
            failed = True
            print(f"The feedback limit `{name}` disagrees, or was not found:", file=sys.stderr)
            for path, value in values.items():
                print(f"  {path}: {value}", file=sys.stderr)
    if failed:
        print("\nMake each limit the same product of integers on both sides.", file=sys.stderr)
        return 1
    print("the editor and the endpoint agree on every feedback limit")
    return 0


sys.exit(main())
