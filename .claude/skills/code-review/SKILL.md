---
description: Review the code we just wrote. Run after a feature works and tests pass.
---

The author is the worst judge of how their code reads: they fill in what they meant. So reviewers who never saw this conversation judge the code first - three reviewers and `/simplify`'s four angles, in one wave - then the author triages all their findings at once and sweeps.

## 0. Load the guidelines

Read [guidelines/GENERAL.md](../../../guidelines/GENERAL.md) in full, plus the on-demand area file(s) matching the code under review (`guidelines/ir-architecture.md`, etc.).

## 1. Lints

Spawn the reviewers of step 2 first, so they read while the lints run: a lint fix is small, and step 5 sweeps it anyway.

Run `cargo clippy --all-targets -p <each crate the diff touched>` from `src/` and fix every warning; `--workspace` only at a plan's last recap. Don't suppress a lint unless it is genuinely wrong for the case - fix it properly. Then run every `scripts/check_*.py` from the repo root but `check_browser_build.py` (a browser build is left to CI): they are CI checks too, and a new package or a rewrapped comment trips them.

Some lints are judgment calls - if the "fix" obscures intent, keep the original and `#[expect(clippy::<lint>, reason = "..")]`. Common offenders: `needless_range_loop`, `too_many_arguments` (don't bundle independent handles into a fake config struct), `derivable_impls` (settings structs keep explicit `Default` - see `guidelines/GENERAL.md`).

## 2. Fresh reviews, with `/simplify`'s angles

Spawn the three reviewers and `/simplify`'s four angles (reuse, simplification, efficiency, altitude, each an agent briefed with its angle as `/simplify` describes it) in parallel, in one message: seven agents, one round. Running `/simplify` after the triage instead costs a second round of agents and a second build-and-test cycle for its fixes. All with the Agent tool (`general-purpose`, never a fork - a fork inherits our context, which is what the review must not have). A reviewer's prompt is its file's content, an angle's its brief, each followed by the scope: the files changed this session and how to see the diff (a commit range, or "the uncommitted changes in these files" - other agents may be editing the same tree, so always name the files).

- [readability-reviewer.md](readability-reviewer.md) - names, what a newcomer misreads, comments, function size. Gets no post-mortems or plan on purpose.
- [guidelines-reviewer.md](guidelines-reviewer.md) - every rule and gotcha of `GENERAL.md` and the matching area files, one at a time, and what the change left stale.
- [design-reviewer.md](design-reviewer.md) - reuse across the workspace, a better shape, and the check that would prevent a recurring mistake.

All seven report and edit nothing. `/simplify` always runs, even where the reviewers cover reuse and simplification: its angles catch what they miss.

## 3. Triage

Triage the seven agents' findings together, deduplicated. For each finding, apply it or reject it with a one-line reason:

- A finding born of a misunderstanding is fixed in the code or in a comment, not dismissed: the next reader will misread it the same way.
- Findings reaching outside the diff are applied too (`guidelines/GENERAL.md`, Code Quality): `/simplify`'s own default of skipping them does not apply here.
- A finding that is a pattern - it could recur anywhere, not a one-off - is fixed with the check that prevents it next time, following the ladder in `/learnings` ("First: can a check enforce it?").
- A finding that changes behaviour someone may have chosen deliberately is raised with the user instead of made.

Then make the check only the author can: does the code do what was decided in this session - every design point agreed on, nothing silently dropped or reinterpreted?
## 4. Apply, once

Apply every finding kept in one pass - one fix agent when the fixes are many - followed by a single build and run of the targeted tests, never one per source of findings.

## 5. Final sweep

Over everything changed - the session's code and the fixes from steps 1 to 4, which nobody reviewed yet:

- **Function size.** Split any function that has grown too big into smaller helpers.
- **Comments.** Read [guidelines/comments.md](../../../guidelines/comments.md) in full and apply it to the comments in the touched files (`///` docs, `//!` blocks, placement). Not a whole-repo sweep.
- **Guidelines.** Using the guidelines loaded in step 0, verify every guideline and gotcha was applied. Fix anything that drifted.

## 6. Re-run step 1 until clean

Fixes from steps 3-5 may have introduced new lints.

Report what was applied, what was rejected and why, and what is raised.
