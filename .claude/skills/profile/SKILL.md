---
description: Find what is slow or what grows, and fix it - or just measure and report. Targets a test or a group, an editor bench scenario, everything, or a user's performance report. Say "just measure" to stop after locating.
---

The tools, their flags and what each measures are in `guidelines/profiling.md`: read it first. This is the order to use them in.

## 1. Target and mode

- **The target**: a test or a group of the tests app, an editor bench scenario, "everything" (both benches whole, the `_extras*` groups included), or a user's performance report (a `performance.json` from a .zip, or a `performance.json.gz` on the endpoint). A report starts at "Locate", once its project reproduces the slowness here.
- **The mode**: "find and fix" runs every step; "just measure" stops after "Locate" and reports.
- **The machine**: plugged in and out of power saving, or the benches refuse budgets and every timing is noisy. Say so if it isn't, and go on only for a rough look.

## 2. Survey

On an optimized build, results kept for the comparisons to come:

- `cargo bench -p tests -- --out <baseline folder>` (filtered to the target), and `cargo bench -p editor -- --out <baseline folder>`: each writes its own file in the folder, a relative path resolved from `src/`.
- `--memory-only` on a debug build for the heap and allocation numbers CI checks.
- The `_extras_soak` group for what grows over a long run.

## 3. Rank

By what the user feels, most first:

- the slowest steady frames, and those whose p95 is far above their median;
- cold first frames and compiles;
- the editor's UI phases and task slices (its bench scenarios, `profiler.frame_times`);
- lane waits (`tasks.read_statistics`);
- heap, allocations per frame, VRAM, what grows in a soak, frames of delay.

## 4. Locate

From the coarsest view to the finest, stopping at the first that names the culprit:

- the op profiler (`--print-counters`, `profiler.read_preview_costs`, the badges) names the op or the node;
- the timing scopes (a bench's `--scope-timings`, the snapshot run's `--scope-timings-out`, `profiler.read_scope_timings`) name the subsystem;
- samply, read with `scripts/summarize_profile.py`, names the function;
- `--features dhat-heap` on the editor bench names what allocates;
- a GPU capture, when the question is what a pass does rather than how long it takes.

In "just measure" mode, report here: the ranked list, what each item's culprit is, and the numbers.

## 5. Fix, one finding at a time

- A fix is verified against the baseline (`--compare`, or `--ab` against the binary before it): it shows as a significant improvement, and nothing else regresses. A fix touching a render path also runs the affected snapshot groups.
- Each fix is its own commit, with the counter assertion or the bench scenario that would catch it coming back.
- A fix that is a design decision - what a node renders, a cache trade-off, a UX change - is raised with the user, not made.
- Friction met on the way goes to the vault with `/obsidian-note`.

## 6. End

- Stop when nothing above the noise floor is left that a correction can fix; what needs design work is filed in the vault.
- Report each fix's before and after, and what was filed rather than fixed.
- With the user's agreement, record the baselines from the improved state (`--update-budgets`), so a later drift is measured from the best numbers. The ceilings are what we call tolerable, written by hand: a fix never lowers them.
