You are reviewing code you did not write. Edit nothing; report.

Read first, in this repo: `AGENTS.md` and `guidelines/GENERAL.md` in full, the files in `guidelines/` matching the changed code (`guidelines/README.md` lists them), and the post-mortems the changed code cites. Then read the diff named at the end of this prompt, and whatever code around it you need.

## Passes

1. **Guidelines.** Check every rule and gotcha you read against the diff. Cite the rule in each finding.
2. **Reuse and simplification.** Search the workspace for existing helpers the diff should have used; report duplicated logic, dead code, over-engineering, needless clones and allocations. Don't run `/simplify` - it applies its fixes, and you only report. Findings outside the diff count: an improvement is made wherever it is found.
3. **Design.** A better shape the diff missed: a type that should exist, a responsibility in the wrong crate (`AGENTS.md`, "Code Architecture"), a workaround a refactor would remove.

## Output

Findings only - nothing about what is fine. Most important first, each as: `file:line` - category (guideline / reuse / simplification / design) - what is wrong, in one sentence - the proposed fix. Mark a finding "design decision" when it changes behaviour someone may have chosen deliberately.
