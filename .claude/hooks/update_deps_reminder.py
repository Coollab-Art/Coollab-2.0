"""SessionStart hook: remind to run /update-deps when the last run is over a month old.

`/update-deps` writes today's date into `.claude/dependencies-updated-on` when it finishes.
"""

import datetime
import json
import pathlib

REMIND_AFTER_DAYS = 30

stamp = pathlib.Path(__file__).resolve().parent.parent / "dependencies-updated-on"
try:
    last_update = datetime.date.fromisoformat(stamp.read_text().strip())
    days = (datetime.date.today() - last_update).days
    status = f"Dependencies were last updated {days} days ago ({last_update})."
except (FileNotFoundError, ValueError):
    days = None
    status = "No dependency update on record (no valid date in .claude/dependencies-updated-on)."

if days is None or days > REMIND_AFTER_DAYS:
    message = f"{status} Consider running /update-deps."
    print(
        json.dumps(
            {
                "systemMessage": message,
                "hookSpecificOutput": {
                    "hookEventName": "SessionStart",
                    "additionalContext": message + " Mention it to the user once, in your first reply.",
                },
            }
        )
    )
