# Ideal Design Gate

*2026 November 7*

*Status: implemented - `.claude/skills/ideal-design/SKILL.md`, `.claude/hooks/require_ideal_design.py`, and the paragraph after "Churn is never a reason" in `AGENTS.md`.*

Agents kept breaking `AGENTS.md`'s "churn is never a reason" rule even though it sits at the top of the file, marked IMPORTANT. The diagnosis: the rule banned *citing* churn, while the failures were elsewhere - the big refactor was never drafted at all, so there was nothing to reject, or it was argued against with reworded reasons ("riskier", "more invasive"). The fix turns the ban into a procedure: `/ideal-design` drafts the end state as if no code existed, then justifies every way the proposal falls short of it on the result alone. A `PreToolUse` hook on `ExitPlanMode` refuses a plan that has neither the procedure's `## Ideal design` section nor a line `Ideal design: skipped - <reason>`.

## Alternatives considered

**Trimming the always-loaded instructions, vs. a procedure.** The user's first idea was to shrink CLAUDE.md to the most important guidelines. About 10k words load at session start (AGENTS.md, `guidelines/GENERAL.md`, the global CLAUDE.md). Moving the sections with a clear trigger (test authoring, the logging table, dependencies) to on-demand files would cut roughly 15%, an unproven gain. Meanwhile a moved rule only applies when the agent recognizes its trigger and opens the file. It would also have blurred which change helped. The rule was already prominent; prominence wasn't what it lacked. Kept as a possible separate task only if the context load turns out to be a problem.

**A reminder injected on every prompt.** A `UserPromptSubmit` hook would keep the rule fresh in context instead of fading as the session grows. Left out: it's redundant once the plan gate exists, costs tokens every turn, and a message that's always there gets tuned out.

**Scanning the plan for churn wording.** Since the failure was arguing against the big option, a hook could block plans containing "less invasive", "smaller diff", "avoids touching" and the like. The user found it overkill: they review every plan and will flag such arguments. The command's own rule (gaps justified only on the result, with those phrases named as non-reasons) covers it. Worth adding later if reworded churn arguments keep reaching plans.

**A `Stop` hook scanning every reply.** It would catch arguments made in conversation, before any plan exists, but it fires on every turn of every task and would trigger on discussions about the rule itself.

**A global command in `~/.claude`, vs. one in the repo.** The habit isn't Coollab-specific, so global was the first proposal. But AGENTS.md can only point to a command every dev's agent has, so it lives in `.claude/commands/`.

**Skipping silently for small tasks, vs. a skip line.** The user wanted small tasks to skip the procedure fully. Tasks that never reach a plan do. A plan for a small task carries one line naming why there is only one reasonable shape. Otherwise the hook can't tell a deliberate skip from a dodge, and deciding "this is small" is exactly where the bias would come back in. With the line, the call is visible at approval.
