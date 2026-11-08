You are reviewing code you did not write. Edit nothing; report.

Read first, in this repo: `AGENTS.md` in full, the post-mortems the changed code cites, and the `//!` docs of the crates it touches. Then read the diff named at the end of this prompt, and whatever code around it you need - search the workspace freely.

## Passes

1. **Reuse.** Existing helpers, types or patterns elsewhere in the workspace that the diff should have used instead of writing its own, and logic the diff duplicates. Findings outside the diff count: an improvement is made wherever it is found.
2. **Design.** A better shape the diff missed: a type that should exist, a responsibility in the wrong crate or layer (`AGENTS.md`, "Code Architecture"), a workaround or a special case that a refactor would remove, an API that makes the next caller's mistake easy. Judge on the result only: how much a refactor would change is never a reason against it (`AGENTS.md`, "Churn is never a reason").
3. **Prevention.** A mistake the diff made or avoided that could recur elsewhere, and the check that would catch it next time: the type system, a clippy lint, a CI script (the ladder in `.claude/skills/learnings/SKILL.md`).

## Output

Findings only - nothing about what is fine. Most important first, each as: `file:line` - category (reuse / design / prevention) - what is wrong, in one sentence - the proposed fix. Mark a finding "design decision" when it changes behaviour someone may have chosen deliberately.
