"""Hooks enforcing Coollab rules a machine can check on the agent's shell commands and edits: the
coding rules of `guidelines/GENERAL.md`, and no commit of leftover conflict markers.

Usage (from .claude/settings.json): python guard_coollab.py pre-shell | post-edit
A failing check prints why on stderr and exits 2; the harness hands that text back to Claude.
"""

import json
import os
import re
import shlex
import subprocess
import sys

NON_ASCII_DASHES = {"–": "an en dash", "—": "an em dash", "→": "an arrow"}

SEPARATORS = set(";&|\n(){}")
# The options git reads before its subcommand that take a value as the next word.
GIT_OPTIONS_WITH_VALUE = {"-C", "-c", "--git-dir", "--work-tree", "--namespace"}


def main():
    event = json.load(sys.stdin)
    tool_input = event.get("tool_input", {})
    if sys.argv[1] == "pre-shell":
        command = tool_input.get("command", "")
        for tokens in cargo_invocations(command):
            if tokens[:1] == ["fmt"] and ("--all" in tokens or not {"-p", "--package"} & set(tokens)):
                fail("`cargo fmt --all` (and bare `cargo fmt` from `src/`) also reformats the naga fork. Format only your changed files with the `rustfmt --edition 2024` recipe from /end-session-recap, or `cargo fmt -p <crate>`.")
            if tokens[:1] == ["run"] and "tests" in tokens and "--release" in tokens:
                fail("Run tests in debug, never `--release`: debug catches overflow and `debug_assert!`s, and CI runs debug.")
        for directory, tokens in git_invocations(command):
            if tokens[:1] == ["commit"]:
                verify_no_conflict_markers(directory)
    elif sys.argv[1] == "post-edit":
        added = tool_input.get("content") or tool_input.get("new_string") or ""
        removed = tool_input.get("old_string") or ""
        introduced = [name for character, name in NON_ASCII_DASHES.items() if added.count(character) > removed.count(character)]
        if introduced:
            fail(f"{tool_input.get('file_path', 'The file')} now contains {' and '.join(introduced)}: use `-` for en/em dashes and `->` for arrows (basic ASCII, `guidelines/GENERAL.md`). Fix it unless the text quotes the character on purpose.")


def cargo_invocations(command):
    """Yield the arguments after `cargo` for each cargo command in a shell line, quoted text excluded."""
    if "cargo" not in command:
        return
    for words in simple_commands(command):
        if words[:1] == ["cargo"]:
            yield words[1:]


def git_invocations(command):
    """Yield `(directory, arguments)` for each git command in a shell line: the `-C` it runs in
    (`None` for the current one), and its words from the subcommand on, git's own options skipped."""
    if "git" not in command:
        return
    for words in simple_commands(command):
        if words[:1] not in (["git"], ["git.exe"]):
            continue
        directory = None
        words = words[1:]
        while words[:1] and words[0].startswith("-"):
            if words[0] == "-C" and len(words) > 1:
                directory = words[1] if directory is None else os.path.join(directory, words[1])
            words = words[2:] if words[0] in GIT_OPTIONS_WITH_VALUE else words[1:]
        yield directory, words


def simple_commands(command):
    """The words of each command of a shell line, split at `&&`, `||`, `;`, `|`, braces, brackets
    and line breaks outside quotes - a command quoted in another's argument (a JSON string, a
    script, a heredoc's lines) is not one - and the `NAME=value` words before it dropped. A line
    that does not lex (an apostrophe in a here-string) is split at its separators instead, quotes
    ignored."""
    command = without_heredoc_bodies(command)
    lexer = shlex.shlex(command, posix=True, punctuation_chars="".join(SEPARATORS))
    lexer.whitespace = " \t\r"
    lexer.whitespace_split = True
    lexer.commenters = ""
    try:
        commands = split_at_separators(list(lexer))
    except ValueError:
        # HACK(Tooling) PowerShell is read with POSIX quoting too; only its plain lines lex.
        commands = [segment.split() for segment in re.split(r"&&|\|\||[;|\n(){}]", command)]
    for words in commands:
        while words and re.fullmatch(r"\w+=\S*", words[0]):
            words = words[1:]
        if words:
            yield words


def without_heredoc_bodies(command):
    """`command` without the text its heredocs (`<<'EOF'` ... `EOF`) feed a command."""
    lines = command.split("\n")
    kept = []
    delimiters = []
    for line in lines:
        if delimiters:
            if line.strip() == delimiters[0]:
                delimiters.pop(0)
            continue
        kept.append(line)
        delimiters = re.findall(r"<<-?\s*['\"]?(\w+)['\"]?", line)
    return "\n".join(kept)


def split_at_separators(tokens):
    commands = [[]]
    for token in tokens:
        if token and set(token) <= SEPARATORS:
            commands.append([])
        else:
            commands[-1].append(token)
    return commands


def verify_no_conflict_markers(directory):
    """Refuses a commit while a changed file holds a conflict marker: what a stash or rebase applied
    onto a moved `main` leaves, compiling nowhere."""
    check = subprocess.run(
        ["git", "diff", "HEAD", "--check"],
        cwd=directory,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        env={**os.environ, "LC_ALL": "C"},
        timeout=5,
    )
    markers = [line for line in check.stdout.splitlines() if "conflict marker" in line]
    if markers:
        fail("Leftover conflict markers - resolve them before committing:\n" + "\n".join(markers))


def fail(reason):
    print(reason, file=sys.stderr)
    sys.exit(2)


main()
