"""Verify every `DOCUMENT_FORMAT` has its note, the last one the constant's value.

`project/folder.rs` notes beside the constant why each format was bumped (`/// - 11: ...`), which
is all a later reader has to tell what an older build misreads. A bump without its note, or a note
left behind by a reverted bump, went unnoticed once (format 9, written by no build).

From the repo root: `python scripts/check_document_format.py`
"""

import pathlib
import re
import sys

FOLDER = pathlib.Path(__file__).resolve().parents[1] / "src/apps/editor/src/project/folder.rs"
CONSTANT = re.compile(r"^pub const DOCUMENT_FORMAT: u32 = (\d+);$", re.MULTILINE)
NOTE = re.compile(r"^/// - (\d+): ", re.MULTILINE)


def main() -> int:
    text = FOLDER.read_text(encoding="utf-8")
    constant = CONSTANT.search(text)
    if constant is None:
        print(f"{FOLDER}: no `pub const DOCUMENT_FORMAT: u32 = N;`", file=sys.stderr)
        return 1
    # The notes are the doc comment right above the constant.
    doc = text[: constant.start()].rsplit("\n\n", 1)[-1]
    notes = [int(note) for note in NOTE.findall(doc)]
    expected = list(range(2, int(constant.group(1)) + 1))
    if notes != expected:
        print(
            f"{FOLDER}: DOCUMENT_FORMAT is {constant.group(1)}, so its notes are {expected}, but they are {notes}",
            file=sys.stderr,
        )
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
