"""PreToolUse hook on ExitPlanMode: block a plan with neither an `Ideal design` section nor a reasoned skip line.

See `.claude/skills/ideal-design/SKILL.md` and `213-Ideal Design Gate.md`.
"""

import json
import pathlib
import re
import sys

tool_input = json.load(sys.stdin).get("tool_input", {})

# ExitPlanMode reads the plan from its file rather than taking it as a parameter: use the content
# the harness passes along when it does, otherwise the plan file it names, otherwise the newest one.
plan = tool_input.get("plan")
if plan is None:
    if "planFilePath" in tool_input:
        plan_file = pathlib.Path(tool_input["planFilePath"])
    else:
        plan_file = max((pathlib.Path.home() / ".claude" / "plans").glob("*.md"), key=lambda path: path.stat().st_mtime)
    plan = plan_file.read_text(encoding="utf-8")

has_section = re.search(r"^#+\s*Ideal design\s*$", plan, re.MULTILINE | re.IGNORECASE)
has_skip = re.search(r"^\W*Ideal design: skipped\s*-\s*\S", plan, re.MULTILINE | re.IGNORECASE)

if not (has_section or has_skip):
    print(
        "The plan has no `## Ideal design` section. Run /ideal-design and put its output in the plan, "
        "or, if the task has only one reasonable shape, add the line `Ideal design: skipped - <reason>`.",
        file=sys.stderr,
    )
    sys.exit(2)
