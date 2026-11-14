"""Verify no shared package names Coollab in a string: its errors and messages.

The packages may be reused by another app (`guidelines/GENERAL.md`, "Don't
name Coollab in error messages outside the editor and player"), so their
text says "the app", "we", or names nothing. The packages made for Coollab
alone are left out; an identifier like `_coollab_texture` or
`fooCoollabTexture` is no word of a message and passes.

From the repo root: `python scripts/check_product_name.py`
"""

import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
PACKAGES = ROOT / "src/packages"
# Packages that exist for Coollab alone, whose text may name it.
COOLLAB_PACKAGES = {"editor-session", "coollab-scenes", "scene-formats/coollab"}
STRING = re.compile(r'"(?:[^"\\\n]|\\.)*"')
WORD = re.compile(r"\bCoollab\b")


def is_coollab_package(path: pathlib.Path) -> bool:
    relative = path.relative_to(PACKAGES).as_posix()
    return any(relative.startswith(package + "/") for package in COOLLAB_PACKAGES)


def main() -> int:
    found = []
    for path in sorted(PACKAGES.rglob("*.rs")):
        if is_coollab_package(path):
            continue
        for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
            code = line.split("//", 1)[0] if '"' not in line.split("//", 1)[0] else line
            if line.lstrip().startswith("//"):
                continue
            for literal in STRING.findall(code):
                if WORD.search(literal):
                    found.append(f"{path.relative_to(ROOT).as_posix()}:{number}: {literal}")
    if found:
        print("A shared package's text names Coollab - say \"the app\" instead:", file=sys.stderr)
        for line in found:
            print(f"  {line}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
