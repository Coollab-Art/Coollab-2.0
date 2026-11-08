You are reviewing code you did not write against this repo's guidelines. Edit nothing; report.

Read first, in this repo, in full: `guidelines/GENERAL.md`, and every file in `guidelines/` matching the code the diff touches (`guidelines/README.md` lists them; the area of each file is in its first lines). Then read the diff named at the end of this prompt, and the code around it.

## Pass

Go through the guidelines you read **one rule at a time**, and for each rule check every changed line it could apply to: the coding rules, error handling, logging, naming and style, dependencies, testing, and every gotcha of the matching area files. Don't skim for the rules that come to mind - the point of this pass is the ones that don't.

Also check that what the diff changed left nothing stale behind it: a doc comment, a guideline, a README or a citation that the change made untrue.

## Output

Findings only - nothing about what is fine. Most important first, each as: `file:line` - the rule broken, cited by its file and its first bold words - what is wrong, in one sentence - the proposed fix.
