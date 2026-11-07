"""Hooks enforcing Coollab rules that a pattern can check: see `guidelines/GENERAL.md`.

Usage (from .claude/settings.json): python guard_coollab.py pre-bash | post-edit
A failing check prints why on stderr and exits 2; the harness hands that text back to Claude.
"""

import json
import re
import sys

NON_ASCII_DASHES = "–—→"


def main():
    event = json.load(sys.stdin)
    tool_input = event.get("tool_input", {})
    if sys.argv[1] == "pre-bash":
        command = tool_input.get("command", "")
        if re.search(r"\bcargo\s+fmt\b", command) and ("--all" in command or not re.search(r"\s(-p|--package)\s", command)):
            fail("`cargo fmt --all` (and bare `cargo fmt` from `src/`) also reformats the naga fork. Format only your changed files with the `rustfmt --edition 2024` recipe from /end-session-recap, or `cargo fmt -p <crate>`.")
        if re.search(r"\bcargo\s+run\b.*-p\s+tests\b.*--release", command):
            fail("Run tests in debug, never `--release`: debug catches overflow and `debug_assert!`s, and CI runs debug.")
    elif sys.argv[1] == "post-edit":
        added = tool_input.get("content") or tool_input.get("new_string") or ""
        removed = tool_input.get("old_string") or ""
        introduced = [character for character in NON_ASCII_DASHES if added.count(character) > removed.count(character)]
        if introduced:
            fail(f"{tool_input.get('file_path', 'The file')} now contains {' '.join(introduced)}: use `-` for en/em dashes and `->` for arrows (basic ASCII, `guidelines/GENERAL.md`). Fix it unless the text quotes the character on purpose.")


def fail(reason):
    print(reason, file=sys.stderr)
    sys.exit(2)


main()
