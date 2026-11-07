---
description: Review the code we just wrote. Run after a feature works and tests pass.
---

Five passes, in order.

## 0. Load the guidelines

Read [guidelines/GENERAL.md](../../../guidelines/GENERAL.md) in full, plus the on-demand area file(s) matching the code under review (`guidelines/ir-architecture.md`, etc.)

## 1. Lints

Run `cargo clippy --workspace --all-targets` from `src/` and fix every warning. Don't suppress with `#[allow(...)]` unless the warning is genuinely wrong for the case - fix it properly.

Some lints are judgment calls - if the "fix" obscures intent, keep the original and `#[allow(clippy::<lint>)]` with a one-line reason. Common offenders: `needless_range_loop`, `too_many_arguments` (don't bundle independent handles into a fake config struct), `derivable_impls` (settings structs keep explicit `Default` - see `guidelines/GENERAL.md`).

## 2. General code quality

Run `/simplify` to surface reuse opportunities, dead code, and over-engineering. Apply every finding it returns, including the ones whose fix reaches outside the diff under review (another crate, a new API, code nobody touched this session): `/simplify`'s own default of skipping those does not apply here (`guidelines/GENERAL.md`, Code Quality). Only a finding that is a design decision - changing behaviour someone may have chosen - is raised with the user instead of made.

## 3. Function size

Look at the functions written or modified. Split any that have grown too big into smaller helpers.

## 4. Comments

Read [guidelines/comments.md](../../../guidelines/comments.md) in full and apply it to the comments in the files touched this session (`///` docs, `//!` blocks, placement). Not a whole-repo sweep.

## 5. Coding guidelines (final sweep)

Using the guidelines loaded in step 0, verify every guideline and gotcha was applied, including in any code modified by the previous passes. Fix anything that drifted.

## Re-run step 1 until clean

Fixes from steps 2-5 may have introduced new lints. Loop on step 1 until clippy is clean.
