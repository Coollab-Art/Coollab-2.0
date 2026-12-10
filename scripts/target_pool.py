"""A pool of cargo target folders the worktrees of this repository take turns on, instead of one each.

    python scripts/target_pool.py   # list the pool: each folder, its owner and when it last built

A worktree's first build compiles every dependency, over 10 GB, again. So the target folders live in
a pool outside the repository, and a new worktree claims one, in its `.cargo/config.toml`
(`setup_worktree.py`): the pool converges to a few folders, each reused conversation after
conversation, and a new one only recompiles the crates of this repository.

A folder has one owner at a time, recorded in it: two worktrees building into one would each find
the other's outputs newer than their own sources, and cargo would take the other's binary as up to
date. A handover is safe because the new owner's files were just checked out, so are newer than
every output in the folder: cargo rebuilds them. In order, a worktree takes:
1. a folder whose owner was deleted (its conversation is over),
2. a new folder, while the pool has fewer than `POOL_SIZE`,
3. the folder idle the longest, if longer than `IDLE_BEFORE_TAKEN`: its owner is sent back to a
   folder of its own (`src/target`), rewriting its cargo config, so it never builds into it again,
4. a new folder past `POOL_SIZE`, when every folder is busy.
"""

import json
import os
import re
import sys
import time
from pathlib import Path

POOL = (Path(os.environ["LOCALAPPDATA"]) if sys.platform == "win32" else Path.home() / ".cache") / "coollab-dev" / "targets"
POOL_SIZE = 4
IDLE_BEFORE_TAKEN_IN_SECONDS = 12 * 60 * 60
OWNER = "owner.json"


def main():
    for folder in sorted(pool_folders()):
        owner = read_owner(folder)
        idle_in_hours = (time.time() - owner_file(folder).stat().st_mtime) / 3600 if owner_file(folder).is_file() else None
        state = "free" if owner is None or not Path(owner).exists() else owner
        print(f"{folder.name}: {state}" + (f", last built {idle_in_hours:.1f} h ago" if idle_in_hours is not None else ""))


def target_folder(checkout):
    """Where `checkout` builds: its cargo config's `target-dir`, else `src/target`."""
    config = Path(checkout) / ".cargo" / "config.toml"
    if config.is_file():
        match = re.search(r'(?m)^target-dir = "(.*)"$', config.read_text(encoding="utf-8"))
        if match:
            return Path(match.group(1))
    return Path(checkout) / "src" / "target"


def claim(worktree):
    """The pool folder `worktree` now owns, and what happened."""
    POOL.mkdir(parents=True, exist_ok=True)
    lock = POOL / "claim.lock"
    # Two worktrees set up at once would both take the same free folder.
    while True:
        try:
            if lock.exists() and time.time() - lock.stat().st_mtime > 60:
                lock.unlink(missing_ok=True)
            lock.touch(exist_ok=False)
            break
        except FileExistsError:
            time.sleep(0.5)
    try:
        return claim_unlocked(Path(worktree).resolve())
    finally:
        lock.unlink(missing_ok=True)


def claim_unlocked(worktree):
    folders = pool_folders()
    for folder in folders:
        owner = read_owner(folder)
        if owner is not None and Path(owner) == worktree:
            return take(folder, worktree), f"Building into {folder} (already this worktree's)"
    for folder in folders:
        owner = read_owner(folder)
        if owner is None or not Path(owner).exists():
            return take(folder, worktree), f"Building into {folder}, left by a deleted worktree"
    if len(folders) < POOL_SIZE:
        return take(new_folder(), worktree), "Building into a new pool folder"
    idle_longest = min(folders, key=lambda folder: owner_file(folder).stat().st_mtime)
    if time.time() - owner_file(idle_longest).stat().st_mtime > IDLE_BEFORE_TAKEN_IN_SECONDS:
        previous_owner = Path(read_owner(idle_longest))
        send_back_to_own_target(previous_owner)
        return take(idle_longest, worktree), f"Building into {idle_longest}, taken from {previous_owner}, idle for over {IDLE_BEFORE_TAKEN_IN_SECONDS // 3600} h"
    return take(new_folder(), worktree), f"Every pool folder is busy: building into a new one past the pool's {POOL_SIZE}"


def mark_used(target_folder):
    """Records a build, so the folder is not taken from its owner while in use."""
    if owner_file(target_folder).is_file():
        owner_file(target_folder).touch()


def take(folder, worktree):
    owner_file(folder).write_text(json.dumps({"owner": str(worktree)}), encoding="utf-8")
    return folder


def send_back_to_own_target(worktree):
    """Rewrites `worktree`'s cargo config to build into its own `src/target` again."""
    config = worktree / ".cargo" / "config.toml"
    if config.is_file():
        own = (worktree / "src" / "target").as_posix()
        config.write_text(re.sub(r'(?m)^target-dir = ".*"$', f'target-dir = "{own}"', config.read_text(encoding="utf-8")), encoding="utf-8")


def new_folder():
    used = {int(folder.name) for folder in pool_folders() if folder.name.isdigit()}
    folder = POOL / str(next(index for index in range(1, len(used) + 2) if index not in used))
    folder.mkdir()
    return folder


def pool_folders():
    return [folder for folder in POOL.iterdir() if folder.is_dir()] if POOL.is_dir() else []


def read_owner(folder):
    try:
        return json.loads(owner_file(folder).read_text(encoding="utf-8"))["owner"]
    except (OSError, ValueError, KeyError):
        return None


def owner_file(folder):
    return folder / OWNER


if __name__ == "__main__":
    main()
