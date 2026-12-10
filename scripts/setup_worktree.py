"""Prepares a fresh git worktree of this repository to build, then starts its first editor build.

    python scripts/setup_worktree.py   # from the new worktree's root

A worktree starts without what git does not carry over: the submodules the build needs, and the
gitignored personal files of the main checkout (`CLAUDE.local.md`, `.claude/settings.local.json`).
The submodules are checked out borrowing the main checkout's objects (`--reference`), so nothing is
downloaded twice. Its `user-data/` is the main checkout's, so every editor built here opens the
user's projects. Its cargo config builds into a target folder of the pool the worktrees take turns
on (`target_pool.py`), builds naga from the checkout of the wgpu fork every worktree shares
(`shared_wgpu.py`), links assimp from the build every worktree shares (`shared_assimp.py`) and,
when sccache is installed, compiles through it. Then what no build has used for weeks is swept. The first build then runs detached (`editor_snapshot.py`), so it is under way
before the first change is made - a build started meanwhile waits for it, then builds what changed.
"""

import shutil
import subprocess
import sys
from pathlib import Path

from shared_assimp import main_checkout_root, shared_assimp_config
from shared_wgpu import shared_wgpu_config
from target_pool import claim, sweep

ROOT = Path(__file__).resolve().parent.parent
# `private-notes` is left out: a contributor has no access to it and the build does not need it.
BUILD_SUBMODULES = ["src-external/wgpu", "src-external/assimp"]
PERSONAL_FILES = ["CLAUDE.local.md", ".claude/settings.local.json"]


def main():
    main_checkout = main_checkout_root(ROOT)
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
        share_user_data(main_checkout)
        write_cargo_config()
    sweep(main_checkout)
    start_detached_build()


def share_user_data(main_checkout):
    """A debug editor keeps its projects and settings in its checkout's `user-data/` (`directories.rs`):
    linked to the main checkout's, every worktree's editor opens the same projects, which outlive it."""
    link = ROOT / "user-data"
    if link.exists():
        return
    target = main_checkout / "user-data"
    target.mkdir(exist_ok=True)
    if sys.platform == "win32":
        # A junction needs no administrator rights, unlike a symbolic link.
        subprocess.run(["cmd", "/c", "mklink", "/J", str(link), str(target)], check=True, capture_output=True)
    else:
        link.symlink_to(target, target_is_directory=True)
    print(f"user-data/ shared with {target}")


def write_cargo_config():
    """The worktree's own cargo config, at its root: cargo reads it from `src/` too, on top of
    `src/.cargo/config.toml`. Never at the main checkout, whose build these would all invalidate."""
    target, message = claim(ROOT)
    print(message)
    build = [f'target-dir = "{target.as_posix()}"']
    sccache = shutil.which("sccache") or shutil.which("sccache", path=str(Path.home() / ".cargo" / "bin"))
    if sccache:
        # What another pool folder already compiled is reused instead of compiled again.
        build.append(f'rustc-wrapper = "{Path(sccache).as_posix()}"')
        print("Compiling through sccache")
    parts = []
    wgpu_config, message = shared_wgpu_config(ROOT)
    print(message)
    if wgpu_config is not None:
        # A key outside any table: before the first one.
        parts.append(wgpu_config)
    parts.append("[build]\n" + "\n".join(build) + "\n")
    assimp_config, message = shared_assimp_config(ROOT, main_checkout_root(ROOT))
    print(message)
    if assimp_config is not None:
        parts.append(assimp_config)
    config = ROOT / ".cargo" / "config.toml"
    config.parent.mkdir(exist_ok=True)
    config.write_text("\n".join(parts), encoding="utf-8")
    exclude_from_git("/.cargo/")


def exclude_from_git(pattern):
    common_dir = subprocess.run(["git", "rev-parse", "--path-format=absolute", "--git-common-dir"], cwd=ROOT, check=True, capture_output=True, text=True).stdout.strip()
    exclude = Path(common_dir) / "info" / "exclude"
    lines = exclude.read_text(encoding="utf-8").splitlines() if exclude.is_file() else []
    if pattern not in lines:
        with exclude.open("a", encoding="utf-8") as file:
            file.write(f"\n# A worktree's own cargo config, written by scripts/setup_worktree.py\n{pattern}\n")


def start_detached_build():
    # A hidden console of its own, not none (`DETACHED_PROCESS`): the git it runs then died with
    # STATUS_CONTROL_C_EXIT once the setup that started it had exited.
    flags = subprocess.CREATE_NO_WINDOW | subprocess.CREATE_NEW_PROCESS_GROUP if sys.platform == "win32" else 0
    snapshots = ROOT / "src" / "target" / "editor-snapshots"
    snapshots.mkdir(parents=True, exist_ok=True)
    # cargo's output goes to `build.log`; this is the script's own, a crash's traceback included.
    script_output = (snapshots / "build-script.log").open("w", encoding="utf-8")
    subprocess.Popen(
        [sys.executable, str(ROOT / "scripts" / "editor_snapshot.py"), "build"],
        cwd=ROOT,
        stdin=subprocess.DEVNULL,
        stdout=script_output,
        stderr=subprocess.STDOUT,
        creationflags=flags,
        start_new_session=sys.platform != "win32",
    )
    print("Building the editor in the background: see src/target/editor-snapshots/build.log and build-script.log")


if __name__ == "__main__":
    main()
