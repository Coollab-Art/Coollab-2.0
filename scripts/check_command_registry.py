"""Verify every command file is registered.

A command is one file under `src/apps/editor/src/command/commands/`, and it is
reachable from the palette, `commands.list`, `POST /command` and MCP only
through its entry in `command/registry.rs`. Forgetting that entry compiles
fine and yields a command no client can name - this is what catches it.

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
REGISTERED = re.compile(r"entry!\(\s*\"[^\"]+\",\s*commands::(\w+)\s*\)")


def main() -> int:
    registered = set(REGISTERED.findall(REGISTRY.read_text(encoding="utf-8")))
    missing = []
    for path in sorted(COMMANDS.glob("*.rs")):
        if path.name == "mod.rs":
            continue
        for command in COMMAND_TYPE.findall(path.read_text(encoding="utf-8")):
            if command not in registered:
                missing.append((path.relative_to(ROOT).as_posix(), command))

    if missing:
        print(f"{len(missing)} command(s) not in command/registry.rs:", file=sys.stderr)
        for file, command in missing:
            print(f"  {file}  {command}", file=sys.stderr)
        print(
            "\nAdd an `entry!(\"area.verb\", commands::Name)` line for each, so the "
            "palette, commands.list, POST /command and MCP can all reach it.",
            file=sys.stderr,
        )
        return 1

    print(f"all {len(registered)} commands are registered")
    return 0


sys.exit(main())
