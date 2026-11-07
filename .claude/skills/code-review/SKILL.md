---
description: Review the code we just wrote. Run after a feature works and tests pass.
---

The author is the worst judge of how their code reads: they fill in what they meant. So two reviewers who never saw this conversation judge everything about how it reads, and the author judges whether it does what was decided, then triages.

## 1. Lints

Run `cargo clippy --workspace --all-targets` from `src/` and fix every warning. Don't suppress with `#[allow(...)]` unless the warning is genuinely wrong for the case - fix it properly.

Some lints are judgment calls - if the "fix" obscures intent, keep the original and `#[allow(clippy::<lint>)]` with a one-line reason. Common offenders: `needless_range_loop`, `too_many_arguments` (don't bundle independent handles into a fake config struct), `derivable_impls` (settings structs keep explicit `Default` - see `guidelines/GENERAL.md`).

## 2. Fresh reviews

Spawn both reviewers in parallel, in one message, with the Agent tool (`general-purpose`, never a fork - a fork inherits our context, which is what the review must not have). Each prompt is its file's content followed by the scope: the files changed this session and how to see the diff (a commit range, or "the uncommitted changes in these files" - other agents may be editing the same tree, so always name the files).

- [readability-reviewer.md](readability-reviewer.md) - names, what a newcomer misreads, comments, function size. Gets no post-mortems or plan on purpose.
- [quality-reviewer.md](quality-reviewer.md) - guidelines, reuse and simplification, design.

They report and edit nothing.

## 3. Triage

For each finding, apply it or reject it with a one-line reason:

- A finding born of a misunderstanding is fixed in the code or in a comment, not dismissed: the next reader will misread it the same way.
- Findings reaching outside the diff are applied too (`guidelines/GENERAL.md`, Code Quality).
- A finding that is a pattern - it could recur anywhere, not a one-off - is fixed with the check that prevents it next time, following the ladder in `/learnings` ("First: can a check enforce it?").
- A finding that changes behaviour someone may have chosen deliberately is raised with the user instead of made.

Then make the check only the author can: does the code do what was decided in this session - every design point agreed on, nothing silently dropped or reinterpreted?

Report what was applied, what was rejected and why, and what is raised.

## 4. Re-run step 1 until clean

Fixes from step 3 may have introduced new lints.
