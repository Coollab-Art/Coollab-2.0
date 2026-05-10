---
description: Review the code we just wrote. Run after a feature works and tests pass.
---

Four passes, in order:

## 1. Lints

Run `cargo xtask clippy --workspace --all-targets` from `src/` and fix every warning. Don't suppress with `#[allow(...)]` unless the warning is genuinely wrong for the case - fix it properly.

Some lints are judgment calls - if the "fix" obscures intent, keep the original and `#[allow(clippy::<lint>)]` with a one-line reason. Common offenders: `needless_range_loop`, `too_many_arguments` (don't bundle independent handles into a fake config struct), `derivable_impls` (settings structs keep explicit `Default` - see CLAUDE.md).

## 2. General code quality

Run `/simplify` to surface reuse opportunities, dead code, and over-engineering.

## 3. Function size

Look at the functions written or modified. Split any that have grown too big into smaller helpers.

## 4. CLAUDE.md guidelines (final sweep)

Re-read [CLAUDE.md](../../CLAUDE.md) and verify every guideline was applied - including in any code modified by the previous three passes. Fix anything that drifted.

## Re-run step 1 until clean

Fixes from steps 2-4 may have introduced new lints. Loop on step 1 until clippy is clean.
