"""Builds the editor into a snapshot you can run while the code keeps changing, and runs the latest one.

    python scripts/editor_snapshot.py build   # cargo build -p editor, then snapshot it
    python scripts/editor_snapshot.py run     # start the latest snapshot, passing it any further arguments

Launch every editor this way (`run --hidden --port 1520`), never `target/debug/editor.exe` nor
`cargo run -p editor`: an editor running from the target folder locks its executable, and every
build of that checkout then fails until it quits.

Each build - into the checkout's target folder, a pool's for a worktree (`target_pool.py`) - is
copied into its own folder of `src/target/editor-snapshots/`, so a running snapshot never
locks the file the next build writes (Windows refuses to overwrite a running executable). A debug
editor finds its resources and `user-data/` through the sources, not beside its executable, so a
moved copy behaves as `cargo run -p editor` would.

`build` doubles as a Claude Code `Stop` hook (`--hook`): a failing build exits 2 with the errors, so
the agent fixes them before ending its turn - once, never twice in a row (`stop_hook_active`).
"""

import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

from target_pool import is_pooled, mark_used, record_build, source_state, target_folder

SRC = Path(__file__).resolve().parent.parent / "src"
SNAPSHOTS = SRC / "target" / "editor-snapshots"
LATEST = SNAPSHOTS / "latest.txt"
LOCK = SNAPSHOTS / "build.lock"
LOG = SNAPSHOTS / "build.log"
# A lock this old was left by a build that was killed.
STALE_LOCK_IN_SECONDS = 2 * 60 * 60
EXECUTABLE = "editor.exe" if sys.platform == "win32" else "editor"
# What the editor may load from beside its executable, copied along with it.
COMPANION_SUFFIXES = (".dll", ".pdb", ".so", ".dylib")
MAX_ERROR_LINES = 60


def main():
    command = sys.argv[1] if len(sys.argv) > 1 else ""
    if command == "build":
        build(as_hook="--hook" in sys.argv)
    elif command == "run":
        run()
    else:
        sys.exit(__doc__)


def build(as_hook):
    if as_hook:
        event = json.load(sys.stdin)
        if event.get("stop_hook_active"):
            # Already blocked once this turn: report, never loop.
            as_hook = False
    SNAPSHOTS.mkdir(parents=True, exist_ok=True)
    # Two builds at once fight over rustup's first install of the pinned toolchain, and over
    # `target/debug/editor.exe` between a build and its copy: wait for the other one, then build
    # what changed since.
    while True:
        try:
            if LOCK.exists() and time.time() - LOCK.stat().st_mtime > STALE_LOCK_IN_SECONDS:
                LOCK.unlink(missing_ok=True)
            LOCK.touch(exist_ok=False)
            break
        except FileExistsError:
            time.sleep(2)
    try:
        build_and_snapshot(as_hook)
    finally:
        LOCK.unlink(missing_ok=True)


def build_and_snapshot(as_hook):
    target = target_folder(SRC.parent)
    mark_used(target)
    # Only a pool folder hands its build over (`target_pool.py`).
    pooled = is_pooled(target)
    sources_before = readable_source_state() if pooled else None
    with LOG.open("w", encoding="utf-8") as log:
        result = subprocess.run(
            [cargo(), "build", "-p", "editor", "--color", "never"],
            cwd=SRC,
            env=build_environment(),
            # Written as it goes, so a long build's progress can be read while it runs.
            stdin=subprocess.DEVNULL,
            stdout=log,
            stderr=subprocess.STDOUT,
        )
    if pooled:
        # Sources edited during the build may or may not be in it: nothing is known of what it
        # compiled. Nor when they cannot be read: no record then, but the snapshot all the same.
        unchanged_during_build = sources_before is not None and readable_source_state() == sources_before
        record_build(target, SRC.parent, succeeded=result.returncode == 0 and unchanged_during_build)
    if result.returncode != 0:
        output = LOG.read_text(encoding="utf-8", errors="replace")
        errors = [line for line in output.splitlines() if not line.lstrip().startswith(("Compiling", "Checking"))]
        message = "Building the editor failed, so the Run editor button still opens the previous build:\n" + "\n".join(errors[-MAX_ERROR_LINES:])
        print(message, file=sys.stderr)
        sys.exit(2 if as_hook else 1)
    built = target / "debug" / EXECUTABLE
    if latest_snapshot_matches(built):
        return
    snapshot = SNAPSHOTS / time.strftime("%Y-%m-%d_%H-%M-%S")
    snapshot.mkdir(parents=True, exist_ok=True)
    shutil.copy2(built, snapshot / EXECUTABLE)
    for companion in built.parent.iterdir():
        if companion.is_file() and companion.suffix in COMPANION_SUFFIXES:
            shutil.copy2(companion, snapshot / companion.name)
    LATEST.write_text(snapshot.name, encoding="utf-8")
    prune_old_snapshots(keep=snapshot)


def readable_source_state():
    """`source_state`, or None when git cannot tell it."""
    try:
        return source_state(SRC.parent)
    except subprocess.CalledProcessError as error:
        print(f"Could not read the sources' state, so this build hands nothing over: {error}", file=sys.stderr)
        return None


def cargo():
    """rustup's `~/.cargo/bin` is missing from the PATH of some shells a hook or a GUI button runs in."""
    return shutil.which("cargo") or shutil.which("cargo", path=str(Path.home() / ".cargo" / "bin")) or "cargo"


def build_environment():
    """On Windows, the PATH as the registry has it now and without Git Bash's `/usr/bin/link.exe`
    (coreutils), which shadows MSVC's linker: rustc would call it by mistake."""
    environment = dict(os.environ)
    if sys.platform == "win32":
        folders = environment.get("PATH", "").split(os.pathsep) + registry_path_folders()
        is_foreign = lambda folder: (Path(folder) / "link.exe").is_file() and "Microsoft Visual Studio" not in folder
        kept = [folder for folder in dict.fromkeys(folders) if folder and not is_foreign(folder)]
        environment["PATH"] = os.pathsep.join(kept)
    return environment


def registry_path_folders():
    """A tool installed after this process started (CMake) is only in the registry's PATH."""
    import winreg

    keys = [
        (winreg.HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment"),
        (winreg.HKEY_CURRENT_USER, r"Environment"),
    ]
    folders = []
    for root, subkey in keys:
        try:
            with winreg.OpenKey(root, subkey) as key:
                value, _ = winreg.QueryValueEx(key, "Path")
        except OSError:
            continue
        folders += [os.path.expandvars(folder) for folder in value.split(os.pathsep)]
    return folders


def latest_snapshot_matches(built):
    previous = latest_snapshot()
    if previous is None:
        return False
    copied = previous / EXECUTABLE
    return copied.is_file() and copied.stat().st_mtime == built.stat().st_mtime and copied.stat().st_size == built.stat().st_size


def prune_old_snapshots(keep):
    for folder in SNAPSHOTS.iterdir():
        if folder.is_dir() and folder != keep:
            # A running snapshot is locked: it goes at a later build.
            shutil.rmtree(folder, ignore_errors=True)


def latest_snapshot():
    if not LATEST.is_file():
        return None
    folder = SNAPSHOTS / LATEST.read_text(encoding="utf-8").strip()
    return folder if folder.is_dir() else None


def run():
    snapshot = latest_snapshot()
    if snapshot is None:
        sys.exit("No editor snapshot yet: run `python scripts/editor_snapshot.py build` first.")
    print(f"Running the editor built at {snapshot.name}")
    sys.exit(subprocess.run([str(snapshot / EXECUTABLE), *sys.argv[2:]], cwd=SRC).returncode)


if __name__ == "__main__":
    main()
