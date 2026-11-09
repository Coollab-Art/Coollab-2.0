"""Verify no Rust comment cites a vault note as an Obsidian wiki-link.

`[[Node Identity]]` renders as a broken intra-doc link in rustdoc, and a grep
for the note's file name misses it: a comment cites a note as
`` `Node Identity.md` ``, like a post-mortem. Only a `[[` followed by a capital
letter counts, so Rust arrays (`[[f64; 4]; 4]`, `[[m00, m01]]`) pass.
`src-external/` and build outputs are not ours.

From the repo root: `python scripts/check_wiki_links_in_comments.py`
"""

import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
WIKI_LINK = re.compile(r"//.*\[\[[A-Z][^\]]*\]\]")


def main() -> int:
    found = []
    for path in (ROOT / "src").rglob("*.rs"):
        if "target" in path.parts:
            continue
        for number, line in enumerate(path.read_text(encoding="utf-8").split("\n"), 1):
            if WIKI_LINK.search(line):
                found.append((path.relative_to(ROOT).as_posix(), number, line.strip()))

    if found:
        print(f"{len(found)} wiki-link(s) in a comment:", file=sys.stderr)
        for file, number, line in found:
            print(f"  {file}:{number}  {line}", file=sys.stderr)
        print("\nCite the note by its file name instead: `Node Identity.md`.", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
