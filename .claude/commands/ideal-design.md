---
description: Design the end state as if no code existed yet, then make every way the proposal falls short of it justify itself on the result alone. Run before any plan or proposal that makes a design choice - its output is the plan's `## Ideal design` section, which a hook on ExitPlanMode requires.
---

Subject: `$ARGUMENTS` if given; otherwise the design question currently being planned.

## 1. External constraints

List what genuinely constrains the design: what the user needs, contracts with other apps or with the project file format, the APIs of external dependencies, runtime cost. Read the current code to find out which contracts are real - but the current code is not itself a constraint. A shape, a signature or a module boundary that exists only because it was written that way goes in step 3, not here.

## 2. Ideal design

Describe the end state you would build if none of the current code existed, meeting only the constraints from step 1. Be concrete: the types, who owns what, where each responsibility lives, the public API. Write it before looking for reasons to keep the current code.

## 3. Gaps

Compare the ideal with the current code and with the proposal you were about to make. For each place the proposal falls short of the ideal, give the reason, and the reason must be about the result: complexity that stays in the code, runtime cost, an unstable dependency API, a constraint from step 1.

These are not reasons, under any wording: how much it changes (files, call sites, signatures, tests), "riskier", "safer", "simpler to land", "less invasive", "smaller diff", "can be done later". The size of a change is never a cost here - see `AGENTS.md`'s IMPORTANT GUIDELINE.

## 4. Recommend

The ideal design is the default recommendation. Recommend something else only where a step-3 gap holds up, and say which gap.

## Output

Put steps 1 to 4, concisely, in the plan under an `## Ideal design` heading.

When the task has only one reasonable shape (a rename, an obvious fix), skip the procedure and write a single line instead, so the call is visible at approval:

`Ideal design: skipped - <why there is only one reasonable shape>`
