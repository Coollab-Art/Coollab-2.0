"""Hooks enforcing Coollab rules that a pattern can check: see `guidelines/GENERAL.md`.

Usage (from .claude/settings.json): python guard_coollab.py pre-bash | post-edit
A failing check prints why on stderr and exits 2; the harness hands that text back to Claude.
"""

import json
import re
import shlex
import sys

NON_ASCII_DASHES = {"–": "an en dash", "—": "an em dash", "→": "an arrow"}


def main():
    event = json.load(sys.stdin)
    tool_input = event.get("tool_input", {})
    if sys.argv[1] == "pre-bash":
        for tokens in cargo_invocations(tool_input.get("command", "")):
            if tokens[:1] == ["fmt"] and ("--all" in tokens or not {"-p", "--package"} & set(tokens)):
                fail("`cargo fmt --all` (and bare `cargo fmt` from `src/`) also reformats the naga fork. Format only your changed files with the `rustfmt --edition 2024` recipe from /end-session-recap, or `cargo fmt -p <crate>`.")
            if tokens[:1] == ["run"] and "tests" in tokens and "--release" in tokens:
                fail("Run tests in debug, never `--release`: debug catches overflow and `debug_assert!`s, and CI runs debug.")
    elif sys.argv[1] == "post-edit":
        added = tool_input.get("content") or tool_input.get("new_string") or ""
        removed = tool_input.get("old_string") or ""
        introduced = [name for character, name in NON_ASCII_DASHES.items() if added.count(character) > removed.count(character)]
        if introduced:
            fail(f"{tool_input.get('file_path', 'The file')} now contains {' and '.join(introduced)}: use `-` for en/em dashes and `->` for arrows (basic ASCII, `guidelines/GENERAL.md`). Fix it unless the text quotes the character on purpose.")


def cargo_invocations(command):
    """Yield the arguments after `cargo` for each cargo command in a shell line, quoted text excluded."""
    for segment in re.split(r"&&|\|\||;|\||\n", command):
        try:
            tokens = shlex.split(segment)
        except ValueError:
            tokens = segment.split()
        if tokens[:1] == ["cargo"]:
            yield tokens[1:]


def fail(reason):
    print(reason, file=sys.stderr)
    sys.exit(2)


main()
