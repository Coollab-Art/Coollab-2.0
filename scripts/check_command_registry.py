"""Verify every command is registered, and named like its file.

A command is one file under `src/apps/editor/src/command/commands/<group>/`,
and it is reachable from the palette, `commands_registry.list`, `POST /command`
and MCP only through its entry in `command/registry.rs`. Forgetting that entry
compiles fine and yields a command no client can name. The entry spells the
id from the file (`history/end_entry.rs` is `history.end_entry`), so the one
thing left to drift is the type name: `EndEntry` must live in `end_entry.rs`,
or the id and the type a reader greps for say different things.

From the repo root: `python scripts/check_command_registry.py`
"""

import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
COMMANDS = ROOT / "src" / "apps" / "editor" / "src" / "command" / "commands"
REGISTRY = ROOT / "src" / "apps" / "editor" / "src" / "command" / "registry.rs"
# `pub struct Foo` (unit or braced) in a command file is the command type.
COMMAND_TYPE = re.compile(r"^pub struct (\w+)", re.MULTILINE)
REGISTERED = re.compile(r"entry!\(\s*(\w+)::(\w+)::(\w+)\s*\)")


def snake_case(name: str) -> str:
    return re.sub(r"(?<!^)(?=[A-Z])", "_", name).lower()


def main() -> int:
    registered = set(REGISTERED.findall(REGISTRY.read_text(encoding="utf-8")))
    problems = []
    for path in sorted(COMMANDS.glob("*/*.rs")):
        if path.name == "mod.rs":
            continue
        group, file = path.parent.name, path.stem
        where = path.relative_to(ROOT).as_posix()
        for command in COMMAND_TYPE.findall(path.read_text(encoding="utf-8")):
            if snake_case(command) != file:
                problems.append(f"  {where}  `{command}` belongs in `{group}/{snake_case(command)}.rs`")
            elif (group, file, command) not in registered:
                problems.append(f"  {where}  no entry - add `entry!({group}::{file}::{command})`")

    if problems:
        print(f"{len(problems)} command(s) wrong:", file=sys.stderr)
        for problem in problems:
            print(problem, file=sys.stderr)
        return 1

    print(f"all {len(registered)} commands are registered and named like their file")
    return 0


sys.exit(main())
