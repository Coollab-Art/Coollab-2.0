"""Verify the editor's `clippy.toml` repeats every rule of `src/clippy.toml`.

Clippy reads only the nearest `clippy.toml`, so the editor's own file replaces
the workspace's: a method the workspace refuses but the editor's list forgets
passes in the GUI editor, unnoticed. The workspace's `disallowed-macros` are
left out on purpose: the editor's error sink is what writes `warn!`.

From the repo root: `python scripts/check_clippy_configs.py`
"""

import pathlib
import sys
import tomllib

ROOT = pathlib.Path(__file__).resolve().parents[1]
WORKSPACE = ROOT / "src/clippy.toml"
EDITOR = ROOT / "src/apps/editor/clippy.toml"
# Keys whose entries the editor must hold too.
REPEATED_LISTS = ["disallowed-methods", "await-holding-invalid-types"]


def paths(config: dict, key: str) -> set[str]:
    return {entry["path"] for entry in config.get(key, [])}


def main() -> int:
    workspace = tomllib.loads(WORKSPACE.read_text(encoding="utf-8"))
    editor = tomllib.loads(EDITOR.read_text(encoding="utf-8"))
    problems = []
    for key in REPEATED_LISTS:
        missing = sorted(paths(workspace, key) - paths(editor, key))
        if missing:
            problems.append(f"`{key}` misses: {', '.join(missing)}")
    for key, value in workspace.items():
        if isinstance(value, bool) and editor.get(key) != value:
            problems.append(f"`{key} = {str(value).lower()}` is not repeated")
    if problems:
        where = EDITOR.relative_to(ROOT).as_posix()
        print(f"{where} must repeat `src/clippy.toml`:", file=sys.stderr)
        for problem in problems:
            print(f"  {problem}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
