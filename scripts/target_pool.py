"""A pool of cargo target folders the worktrees of this repository take turns on, instead of one each.

    python scripts/target_pool.py   # list the pool: each folder, its owner and when it last built

A worktree's first build compiles every dependency, over 10 GB, again. So the target folders live in
a pool outside the repository, and a new worktree claims one, in its `.cargo/config.toml`
(`setup_worktree.py`): the pool converges to a few folders, each reused conversation after
conversation, and a new one only recompiles the crates of this repository.

A folder has one owner at a time, recorded in it: two worktrees building into one would each find
the other's outputs newer than their own sources, and cargo would take the other's binary as up to
date. A new owner's files were just checked out, so are newer than every output in the folder,
which would rebuild every crate of this repository: the files identical to what the folder last
built are aged instead (`hand_over`), so only what differs rebuilds. In order, a worktree takes:
1. a folder whose owner was deleted (its conversation is over),
2. a new folder, while the pool has fewer than `POOL_SIZE`,
3. the folder idle the longest, if longer than `IDLE_BEFORE_TAKEN`: its owner is sent back to a
   folder of its own (`src/target`), rewriting its cargo config, so it never builds into it again,
4. a new folder past `POOL_SIZE`, when every folder is busy.
"""

import json
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

POOL = (Path(os.environ["LOCALAPPDATA"]) if sys.platform == "win32" else Path.home() / ".cache") / "coollab-dev" / "targets"
POOL_SIZE = 4
IDLE_BEFORE_TAKEN_IN_SECONDS = 12 * 60 * 60
OWNER = "owner.json"
BUILT_FROM = "built_from.json"
UNUSED_CRATE_DAYS = 14
UNUSED_SHARED_DAYS = 30
# Older than any output, so cargo takes a file aged to it as built.
OLD_TIME = 946684800  # 2000-01-01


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


def sweep(main_checkout, dry_run=False, unused_crate_days=None):
    """Deletes what no build has used for a while: in each pool folder and the main checkout's own,
    the outputs of the crates no build read in `UNUSED_CRATE_DAYS`, and the shared builds of assimp
    and checkouts of wgpu not used in `UNUSED_SHARED_DAYS`, but for the main checkout's current ones.

    A crate's outputs are its `.fingerprint/<crate>-<hash>/`, which cargo reads at every build that
    includes the crate, refreshing its access time, and everything else named `<...>-<hash>` in
    `deps/`, `build/` and `incremental/`. Deleting one cargo still wanted only rebuilds it.
    `dry_run` only reports what it would delete."""
    now = time.time()
    freed = 0
    unused_crate_days = UNUSED_CRATE_DAYS if unused_crate_days is None else unused_crate_days

    def delete(path):
        if dry_run:
            return
        if path.is_dir() and not path.is_symlink():
            shutil.rmtree(path, ignore_errors=True)
        else:
            path.unlink(missing_ok=True)

    for target in [*pool_folders(), Path(main_checkout) / "src" / "target"]:
        profile = target / "debug"
        fingerprints = profile / ".fingerprint"
        if not fingerprints.is_dir():
            continue
        unused_hashes = set()
        for crate in fingerprints.iterdir():
            last_read = max((file.stat().st_atime for file in crate.iterdir()), default=crate.stat().st_mtime)
            if now - last_read > unused_crate_days * 86400:
                unused_hashes.add(crate.name.rsplit("-", 1)[-1])
        if not unused_hashes:
            continue
        for folder in [fingerprints, profile / "deps", profile / "build", profile / "incremental"]:
            if not folder.is_dir():
                continue
            for entry in folder.iterdir():
                if output_hash(entry.name) in unused_hashes:
                    freed += size_of(entry)
                    delete(entry)
    for submodule in ["assimp", "wgpu"]:
        shared_root = POOL.parent / submodule
        if not shared_root.is_dir():
            continue
        # Both name a shared copy by the submodule's commit first.
        current_commit = git_lines(main_checkout, "rev-parse", f"HEAD:src-external/{submodule}")[0][:12]
        for shared in shared_root.iterdir():
            if not shared.name.startswith(current_commit) and now - shared.stat().st_mtime > UNUSED_SHARED_DAYS * 86400:
                freed += size_of(shared)
                delete(shared)
    if freed:
        print(f"{'Would sweep' if dry_run else 'Swept'} {freed / 1e9:.1f} GB no build used for weeks")


def output_hash(name):
    """The `<hash>` of a `<crate>-<hash>` output, its extensions dropped: `libnaga-51a8...rlib`."""
    stem = name.split(".", 1)[0]
    return stem.rsplit("-", 1)[-1] if "-" in stem else None


def size_of(path):
    if path.is_file():
        return path.stat().st_size
    return sum(file.stat().st_size for file in path.rglob("*") if file.is_file())


def is_pooled(target_folder):
    return owner_file(target_folder).is_file()


def record_build(target_folder, checkout, succeeded):
    """Records the sources a build of `target_folder` compiled, for the next owner to skip what it
    shares with them. A failed build forgets it instead: crates it did not get to are older than the
    sources now in the checkout, which a handover would take as built."""
    record = target_folder / BUILT_FROM
    if not owner_file(target_folder).is_file():
        return
    if not succeeded:
        record.unlink(missing_ok=True)
        return
    record.write_text(json.dumps(source_state(checkout)), encoding="utf-8")


def take(folder, worktree):
    previous_owner = read_owner(folder)
    owner_file(folder).write_text(json.dumps({"owner": str(worktree)}), encoding="utf-8")
    if previous_owner is not None and Path(previous_owner) != worktree:
        hand_over(folder, worktree)
    return folder


def hand_over(folder, worktree):
    """Gives the files of `worktree` that are the same as what the folder was last built from an old
    modification time, so cargo takes their crates as built, as they are.

    cargo decides a crate is stale by comparing modification times, never contents, and every file
    of a fresh worktree was just checked out, so is newer than every output. Only the files known to
    be identical are aged: those that differ, and any we cannot compare, stay newer than the outputs,
    and rebuild. So do the crates that bake their checkout's path in (`env!("CARGO_MANIFEST_DIR")`),
    always: kept, they would still point into the previous owner's folder."""
    record = folder / BUILT_FROM
    if not record.is_file():
        return
    built_from = json.loads(record.read_text(encoding="utf-8"))
    record.unlink()
    path_baking_crates = crates_baking_their_path(worktree)
    aged = 0
    for repository, state in built_from["repositories"].items():
        repository_root = worktree / repository
        unchanged = unchanged_files(repository_root, state)
        for relative in unchanged:
            file = repository_root / relative
            if any(crate in file.parents for crate in path_baking_crates):
                continue
            try:
                os.utime(file, (OLD_TIME, OLD_TIME))
                aged += 1
            except OSError:
                pass
    print(f"Handed over: {aged} files kept as built")


def source_state(checkout):
    """The commit and the uncommitted files of the repository and each submodule cargo compiles (a
    crate at its root: not assimp, built apart), by path."""
    repositories = {".": repository_state(checkout)}
    # Submodules are the index's gitlinks (mode 160000): `git submodule status` would also scan each
    # for changes, seconds for assimp.
    for line in git_lines(checkout, "ls-files", "--stage"):
        mode, _, _, path = line.split(maxsplit=3)
        if mode != "160000":
            continue
        if (checkout / path / ".git").exists() and (checkout / path / "Cargo.toml").is_file():
            repositories[path] = repository_state(checkout / path)
    return {"repositories": repositories}


def repository_state(root):
    dirty = [line[3:].strip('"') for line in git_lines(root, "status", "--porcelain=v1", "-uall", "--ignore-submodules=all")]
    return {"commit": git_lines(root, "rev-parse", "HEAD")[0], "dirty": [path.split(" -> ")[-1] for path in dirty]}


def unchanged_files(root, state):
    """The tracked files of `root` the same as in `state`: none if `root` is not a repository, or
    cannot compare with `state`'s commit."""
    if not (root / ".git").exists():
        return []
    try:
        changed = set(git_lines(root, "diff", "--name-only", state["commit"], "HEAD"))
        changed |= set(state["dirty"])
        changed |= set(repository_state(root)["dirty"])
        return [path for path in git_lines(root, "ls-files") if path not in changed]
    except subprocess.CalledProcessError:
        return []


def crates_baking_their_path(worktree):
    """The folders of the crates whose code reads `CARGO_MANIFEST_DIR` at compile time."""
    crates = set()
    try:
        files = git_lines(worktree, "grep", "-l", "CARGO_MANIFEST_DIR", "--", "src")
    except subprocess.CalledProcessError:
        # `git grep` fails when nothing matches.
        files = []
    for relative in files:
        folder = (worktree / relative).parent
        while folder != worktree and not (folder / "Cargo.toml").is_file():
            folder = folder.parent
        crates.add(folder)
    return crates


def git_lines(root, *arguments):
    output = subprocess.run(["git", "-c", "core.quotepath=false", *arguments], cwd=root, check=True, capture_output=True, text=True, encoding="utf-8").stdout
    return [line for line in output.splitlines() if line]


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
