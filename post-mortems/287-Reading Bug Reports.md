# Reading Bug Reports

*2026 November 22*

Reading a report meant the Cloudflare dashboard, downloading `report.json` and `log.txt.gz` one by one, and nothing an agent could do on its own. Now `scripts/fetch_report.py` lists and downloads them, and `/investigate-report <id>` takes a report from its id to a fix, then deletes it.

## Alternatives considered

**Each part its own object in R2, vs. one archive per report.** The endpoint splits the editor's one JSON body into `report.json`, `log.txt.gz`, `project.zip` and `performance.json.gz`. The separate downloads were what made reading annoying, but the script now fetches the whole folder in one command, so that cost is gone; meanwhile the dashboard can still preview `report.json`, and the parts stay stored compressed, not base64'd inside a JSON. Building a zip in the Worker would have needed a library or a hand-written zip writer.

**The S3 API signed by hand, vs. `boto3`, `rclone` or `wrangler`.** R2 speaks S3, and the script needs three calls (list, get, delete): Signature V4 is forty lines of the standard library, so the script has no dependency to install. `wrangler r2 object` gets one object at a time, with no listing, and logs in through a browser.

**Deleting a report once it is handled, vs. tracking its status somewhere.** A vault note or a GitHub issue per report was the first proposal, since nothing recorded which reports were fixed. Deleting is simpler and keeps less personal data: the bucket holds only what is left to do, and what stays of a fixed report is its id in the fix's commit (`git log --grep <id>`). The reporter's email is the one thing still needed after the fix; the user answers reporters by hand for now, so the skill writes the email in the conversation before deleting. A report that doesn't reproduce, or won't be fixed, is deleted once the user has answered the reporter; the bucket's 2-month lifecycle catches what is forgotten.

**Two R2 tokens, vs. one read-write token.** Everything but deleting uses a read-only token; `--delete` alone reads a read-write one, accepts only a whole report id and deletes only that folder. R2 has no undo, so a bug in the listing or a wrong prefix with a write token would lose reports for good; the skill also asks before each deletion.
