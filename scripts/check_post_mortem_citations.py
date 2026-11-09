"""Verify every `NNN-Title.md` post-mortem citation resolves to a real file.

Citations live in doc comments and markdown, so nothing compiles or tests them -
an identifier rename seds straight through the citation string and silently
breaks the link (`Irn*` -> `Dtn*` once turned `90-LoadImage Path Pin...` into
`90-DtnLoadImage Path Pin...`). Run it after any sweeping rename. A citation
wrapped across two lines is refused too: grep, and whoever looks for the
file's name, would miss it.

From the repo root: `python scripts/check_post_mortem_citations.py`
"""

import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
CITATION = re.compile(r"`(\d+-[^`\n]*?\.md)`")
# A citation wrapped onto the next line: its opening half ends the line.
WRAPPED_START = re.compile(r"`(\d+-[^`]*)$")


def post_mortems():
    yield from (ROOT / "post-mortems").glob("*.md")


def files_that_cite():
    """Everywhere a citation must resolve - post-mortems included, since they cite
    each other and a citation is always written out in full (never elided)."""
    for folder, pattern in (("src", "*.rs"), ("src", "*.md"), ("guidelines", "*.md"), (".claude", "*.md"), ("obsidian-vault", "*.md")):
        yield from (path for path in (ROOT / folder).rglob(pattern) if "target" not in path.parts)
    yield from post_mortems()
    yield ROOT / "AGENTS.md"


def main() -> int:
    existing = {path.name for path in post_mortems()}
    broken = []
    wrapped = []
    total = 0
    for path in files_that_cite():
        if not path.is_file():
            continue
        lines = path.read_text(encoding="utf-8").split("\n")
        for number, line in enumerate(lines, 1):
            if WRAPPED_START.search(line):
                wrapped.append((path.relative_to(ROOT).as_posix(), number))
            for match in CITATION.finditer(line):
                total += 1
                if match.group(1) not in existing:
                    broken.append((path.relative_to(ROOT).as_posix(), number, match.group(1)))

    if wrapped:
        print(f"{len(wrapped)} post-mortem citation(s) wrapped across two lines:", file=sys.stderr)
        for file, number in wrapped:
            print(f"  {file}:{number}", file=sys.stderr)
        print("\nRewrap each so the file name sits on one line.", file=sys.stderr)
    if broken:
        print(f"{len(broken)} broken post-mortem citation(s):", file=sys.stderr)
        for file, number, name in broken:
            print(f"  {file}:{number}  {name}", file=sys.stderr)
        print(
            "\nEach must name a file in post-mortems/. If a "
            "post-mortem was renamed, update the citations; if a rename swept through a "
            "citation string, restore it.",
            file=sys.stderr,
        )
    if broken or wrapped:
        return 1

    print(f"all {total} post-mortem citations resolve")
    return 0


sys.exit(main())
