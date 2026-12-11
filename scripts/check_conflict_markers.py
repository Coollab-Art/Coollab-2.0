"""Verify no tracked file holds a leftover merge conflict marker.

A stash or rebase applied onto a moved `main` leaves `<<<<<<<` and `>>>>>>>` lines that compile
nowhere, and in a `.md` or `.json5` file nothing else notices them: they reached `main` once
(`570dfbeef`). Text files only; `src-external/` is not ours.

From the repo root: `python scripts/check_conflict_markers.py`
"""

import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
MARKER = re.compile(r"^(<{7}|>{7})( |$)", re.MULTILINE)
# The reference images and other assets are many and big; none is text.
TEXT_SUFFIXES = {".rs", ".md", ".toml", ".json", ".json5", ".yml", ".yaml", ".py", ".wgsl", ".glsl", ".fs", ".vs", ".txt", ".csv", ".js", ".ts", ".tsx", ".css", ".html", ".clbmeta", ".sh", ".ps1"}


def main() -> int:
    tracked = subprocess.run(["git", "ls-files", "-z"], cwd=ROOT, capture_output=True, check=True).stdout
    found = []
    for name in tracked.decode("utf-8").split("\0"):
        path = ROOT / name
        if name.startswith("src-external/") or path.suffix.lower() not in TEXT_SUFFIXES:
            continue
        try:
            text = path.read_text(encoding="utf-8")
        except (UnicodeDecodeError, OSError):
            continue  # Not UTF-8, or a submodule's folder.
        for marker in MARKER.finditer(text):
            number = text.count("\n", 0, marker.start()) + 1
            found.append(f"{name}:{number}: {marker.group(0).strip()}")

    if found:
        print(f"{len(found)} leftover conflict marker(s):", file=sys.stderr)
        for line in found:
            print(f"  {line}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
