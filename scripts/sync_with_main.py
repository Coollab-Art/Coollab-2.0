"""Brings this checkout up to date with `origin/main`: fetch, then rebase onto it.

    python scripts/sync_with_main.py

Uncommitted changes are kept (`--autostash`). A rebase that conflicts is aborted, leaving the checkout
as it was, and says so: resolving it is a decision, not something to do unattended. Prints one line
either way, which a Claude Code `SessionStart` hook hands to the agent.
"""

import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def main():
    fetch = git("fetch", "--quiet", "origin")
    if fetch.returncode != 0:
        print(f"Could not fetch origin, so this checkout may be behind main: {fetch.stderr.strip()}")
        return
    behind = int(git("rev-list", "--count", "HEAD..origin/main").stdout.strip() or 0)
    if behind == 0:
        print("Up to date with origin/main.")
        return
    rebase = git("rebase", "--autostash", "origin/main")
    if rebase.returncode != 0:
        git("rebase", "--abort")
        print(f"origin/main has {behind} new commits, but rebasing onto them conflicts, so this checkout was left as it was. Rebase by hand: git rebase --autostash origin/main")
        return
    print(f"Rebased onto origin/main: {behind} new commits.")


def git(*arguments):
    return subprocess.run(["git", *arguments], cwd=ROOT, capture_output=True, text=True, encoding="utf-8", errors="replace")


if __name__ == "__main__":
    sys.exit(main())
