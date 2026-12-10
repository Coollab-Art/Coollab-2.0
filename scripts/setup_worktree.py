"""Prepares a fresh git worktree of this repository to build, then starts its first editor build.

    python scripts/setup_worktree.py   # from the new worktree's root

A worktree starts without what git does not carry over: the submodules the build needs, and the
gitignored personal files of the main checkout (`CLAUDE.local.md`, `.claude/settings.local.json`).
The submodules are checked out borrowing the main checkout's objects (`--reference`), so nothing is
downloaded twice. The first build then runs detached (`editor_snapshot.py`), so it is under way
before the first change is made - a build started meanwhile waits for it, then builds what changed.
"""

import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# `private-notes` is left out: a contributor has no access to it and the build does not need it.
BUILD_SUBMODULES = ["src-external/wgpu", "src-external/assimp"]
PERSONAL_FILES = ["CLAUDE.local.md", ".claude/settings.local.json"]


def main():
    main_checkout = main_checkout_root()
    for submodule in BUILD_SUBMODULES:
        reference = main_checkout / submodule
        borrow = ["--reference", str(reference)] if main_checkout != ROOT and (reference / ".git").exists() else []
        # Draco's sources in assimp pass Windows' 260-character limit in a worktree folder deeper
        # than the main checkout. Given on the command line, the setting reaches the submodule's clone.
        subprocess.run(["git", "-c", "core.longpaths=true", "submodule", "update", "--init", "--recursive", *borrow, submodule], cwd=ROOT, check=True)
    if main_checkout != ROOT:
        for personal_file in PERSONAL_FILES:
            source = main_checkout / personal_file
            if source.is_file():
                (ROOT / personal_file).parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(source, ROOT / personal_file)
    start_detached_build()


def main_checkout_root():
    common_dir = subprocess.run(
        ["git", "rev-parse", "--path-format=absolute", "--git-common-dir"], cwd=ROOT, check=True, capture_output=True, text=True
    ).stdout.strip()
    return Path(common_dir).parent.resolve()


def start_detached_build():
    flags = subprocess.DETACHED_PROCESS | subprocess.CREATE_NEW_PROCESS_GROUP if sys.platform == "win32" else 0
    subprocess.Popen(
        [sys.executable, str(ROOT / "scripts" / "editor_snapshot.py"), "build"],
        cwd=ROOT,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        creationflags=flags,
        start_new_session=sys.platform != "win32",
    )
    print("Building the editor in the background: see src/target/editor-snapshots/build.log")


if __name__ == "__main__":
    main()
