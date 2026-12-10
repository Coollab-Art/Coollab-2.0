"""Builds every worktree of this repository against one checkout of the wgpu fork, at one path.

    python scripts/shared_wgpu.py   # print the cargo config pointing at the shared checkout

`naga` comes from `src-external/wgpu`, outside the `src/` workspace, and cargo identifies a crate
outside the workspace by its absolute path: in a new worktree it is a new crate, which rebuilds,
and every crate of the workspace above it after it. So each commit of the fork is checked out once,
outside the repository (borrowing the main checkout's objects, `--shared`), and a worktree's cargo
config overrides `naga` with it (`paths`, which the crates it depends on by path follow): one path
for every worktree, so `naga` is built once per pool folder (`target_pool.py`) and stays built.

The shared checkout is never edited: to change the fork, a worktree removes the `paths` line from
its `.cargo/config.toml`, and builds its own `src-external/wgpu` again.
"""

import os
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SUBMODULE = "src-external/wgpu"
SHARED = (Path(os.environ["LOCALAPPDATA"]) if sys.platform == "win32" else Path.home() / ".cache") / "coollab-dev" / "wgpu"


def main():
    config, message = shared_wgpu_config(ROOT)
    print(message)
    if config is not None:
        print(config)


def shared_wgpu_config(checkout):
    """The cargo config building `naga` from the shared checkout of `checkout`'s fork commit, checking
    it out first if missing - None if it cannot be - and what it did."""
    commit = git(checkout, "rev-parse", f"HEAD:{SUBMODULE}")
    shared = SHARED / commit[:12]
    if not (shared / "naga" / "Cargo.toml").is_file():
        common_dir = Path(git(checkout, "rev-parse", "--path-format=absolute", "--git-common-dir"))
        source = common_dir / "modules" / SUBMODULE
        if not source.is_dir():
            return None, f"No clone of {SUBMODULE} to share yet: this checkout builds its own."
        staging = shared.with_name(shared.name + ".partial")
        subprocess.run(["git", "clone", "--quiet", "--shared", "--no-checkout", str(source), str(staging)], check=True)
        # Like the submodules, its files pass Windows' 260-character limit in a deep folder.
        subprocess.run(["git", "-c", "core.longpaths=true", "checkout", "--quiet", commit], cwd=staging, check=True)
        subprocess.run(["git", "config", "core.longpaths", "true"], cwd=staging, check=True)
        # Renamed into place last, so a shared checkout is complete or absent.
        staging.rename(shared)
    # Recently used: the sweep keeps it (`target_pool.sweep`).
    os.utime(shared)
    return f'paths = ["{(shared / "naga").as_posix()}"]\n', f"Building naga from the shared checkout in {shared}"


def git(checkout, *arguments):
    return subprocess.run(["git", *arguments], cwd=checkout, check=True, capture_output=True, text=True).stdout.strip()


if __name__ == "__main__":
    main()
