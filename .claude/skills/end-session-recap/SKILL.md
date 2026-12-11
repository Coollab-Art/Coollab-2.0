---
description: Recap the session, dispatch every finding to its right destination via the specialized commands, and update direct-edit docs
---

## 1. Compaction check

If the conversation was compacted (look for a summary message mentioning compaction or a transcript file path), read the full transcript JSONL file using Read and Grep tools (NOT Python/Bash - the file is plain text, one JSON object per line). Without the original transcript, classification and post-mortem writing will miss critical detail.

## 2. Walk the session and classify findings

Go through what actually happened - code changes, discussions, surprises, decisions made, rules agreed on, ideas raised. For each finding, decide which bucket it belongs in using this dispatch table (the full map of homes is in `guidelines/README.md`).

**Mental model:** the cut is **implemented vs not**. A hard decision whose code landed - what we chose, the alternatives, why - goes in a post-mortem. Everything else goes in Obsidian: what is still open (leaning, researching, a TODO, an idea), and a decision firmly made but not built yet, kept as a plan with its full rejected alternatives so the session that implements it doesn't re-propose them. When this session implemented a plan from the vault, move its alternatives into the post-mortem, reconciled with what shipped, and shrink the vault note to a pointer.

| Finding                                                                                                                                                                                    | Destination                                                                                    | How                                                 |
| ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------- | --------------------------------------------------- |
| Hard decision that's **implemented** and was **genuinely contested** (a rejected alternative a future agent would plausibly re-propose)                                                    | `post-mortems/`                                                                                | Run `/post-mortem` (it skips uncontested decisions) |
| TODO or HACK tied to a specific line or block of code                                                                                                                                      | The source file itself                                                                         | Add a `// TODO` or `// HACK` comment inline         |
| Forward-looking idea, TODO, plan, research note, alternatives still being weighed, open question (not tied to one specific spot in the code)                                               | `obsidian-vault/Coollab/`                                                                      | Run `/obsidian-note`                                |
| Design friction hit while implementing - a workaround invented, a missing API, a layering smell, a constraint routed around                                                               | `obsidian-vault/Coollab/`, filed under whatever *caused* it                                    | Should already be filed (AGENTS.md says file it the moment it's hit) - this row is the backstop for what slipped through |
| Implemented work that's now done (referenced as a TODO in the vault, or as a `// TODO`/`// HACK` comment in code)                                                                          | Vault items + in-code comments                                                                 | Run `/todos-cleanup`                                |
| Coding rule we want to follow, OR surprising behavior of external code                                                                                                                     | the `guidelines/` folder (main file or subsystem file, right subsection or `## Gotchas`)       | Run `/learnings`                                    |
| An invariant our own type owns                                                                                                                                                             | The `///` on that type (a one-line gotcha pointing at it only if it is broken in new code elsewhere) | Run `/dev-doc`                                      |
| Architecture / code-structure documentation                                                                                                                                                | Crate `lib.rs` `//!` block, co-located `README.md`, or doc comments on the relevant type/trait | Run `/dev-doc` (it routes to the right destination) |
| Personal quirk specific to this user (e.g. "never edit `wip.md`")                                                                                                                          | `memory/MEMORY.md`                                                                             | Apply the auto-memory rules from the system prompt  |

A single session typically produces multiple findings across several buckets. Don't try to batch them - invoke each specialized command per finding (or per cluster of related findings going to the same destination), so each gets the attention its rules require.

## 3. Documentation freshness check

Co-located docs only stay honest if someone checks them when the code changes. Run two passes:

### Pass 1 - Diff-driven (cheap, targeted)

For every file modified this session, verify related documentation still matches reality:

1. **Doc comments on changed code.** If a `///` doc comment sits on a type/trait/function whose signature or contract changed, re-read it and confirm it still describes what the code does. If a `pub` item was renamed or removed, grep nearby docs (the same file, sibling files, parent `lib.rs`) for its old name.
2. **Crate-level `//!` blocks.** If `lib.rs` was changed in a way that affects what the crate is for (new entry point, removed pattern, restructured ownership), re-read the `//!` block.
3. **Co-located `README.md`.** Scan any `README.md` in the same directory or parent-up-to-crate-root for references to the changed file or its symbols.

### Pass 2 - AGENTS.md, guidelines/, GETTING_STARTED.md sweep (broader, every recap)

AGENTS.md (and the `guidelines/GENERAL.md` it `@`-imports, plus the on-demand `guidelines/*.md` area files) is the single source of truth (auto-loaded by Claude Code via CLAUDE.md's `@`-import; also surfaced to humans via GETTING_STARTED.md). Stale entries have outsized impact. Don't trust that they'll be caught by Pass 1 - an entry can go stale because *other* sessions changed the surrounding code, not the session you're recapping. Sweep:

1. **Repo layout.** Did any top-level folder appear, disappear, or get renamed? Are the descriptions still accurate?
2. **Apps and packages.** Is each listed app still present in `src/apps/`, with the right status (active / deprecated / local-only)? Are the listed `src/packages/` entries complete? Is the "only create a new package when..." rule still phrased correctly given current usage?
3. **Architecture description** (Three Big Components, Code is plain data, Data vs Value vs Encoding). Does the description still match the workspace? Are component file paths and key types current? Are the active vs deprecated app statuses correct?
4. **Coding Guidelines** (`guidelines/`). Are the cited file paths and types still accurate? (e.g. "use `Error`/`Result` from `src/packages/utils/src/error/`" is only useful if that file still exists and exports those types.)
5. **Gotchas** (`guidelines/`). For each entry, ask: does the load-bearing symbol still exist? Is the cited Post-Mortem still describing current code? Does the invariant still apply to *active* (non-deprecated) code? An invariant that only applies to deprecated code clutters context and should be removed (anyone touching the deprecated code can read the Post-Mortem directly). Is it still a gotcha by `guidelines/README.md`'s definition, or has it become an invariant of our own that belongs on its owner? Does it pass that file's bar, or would its error message alone lead anyone to the fix (then delete it)?
6. **GETTING_STARTED.md.** Holds first-time setup only (clone with submodules, system packages). Are those steps still current? If non-setup content has crept in, route it back into AGENTS.md.
7. **`guidelines/testing.md`** explains the workflow of using the test framework to develop new features, plus the rules a test should follow. Are the steps still up to date? Is how the test framework works still described accurately?

Then run `python scripts/report_auto_loaded_context.py`. Over budget goes under "probably-stale" below, with the biggest sections it lists, for the user to decide what moves (the ranking test is in `/learnings`).

Update stale entries in the same recap pass - don't defer. If an entry is wrong but you're not sure of the fix, surface it to the user rather than leaving stale text in place.

### Reporting

Tell the user, in this order:
- "Verified N docs / M AGENTS.md entries - all consistent" if everything checks out.
- "Updated X, Y, Z to reflect changes" with a one-line summary of each fix made automatically.
- "Found probably-stale at A, B - please review" for cases where a fix is needed but the right answer isn't obvious.

The recap of one step of a multi-step plan runs every section, on that step's work. The plan's last recap adds what only the whole plan shows: workspace-wide clippy, one read across the plan's diff for names and patterns that disagree between steps, and the CI run that replaces the full suites (`guidelines/GENERAL.md`, Testing): ask the user to push, then dispatch it and report its result.

## 4. Test sweep

1. **Run the few tests the work has a reason to have moved** (`guidelines/GENERAL.md`, Testing): the unit tests of the crates it touched, and the 2-3 snapshot tests exercising the render path it changed (none if nothing could move a pixel), with `--test Name` from `src/`. Never a full suite. Treat a failure as a judgment call per `guidelines/GENERAL.md` - a reference refreshed for an intended change is reported to the user.
2. **Check the timing budgets when the work has a named reason to change performance** - a hot path, a cache, a frame's work, an allocation pattern - and only on what it could move: `cargo bench -p tests -- --verify-budgets --group <group> --out DIR` and `cargo bench -p editor -- --verify-budgets --scenario <scenario> --out DIR` from `src/` (`guidelines/profiling.md`), the machine plugged in, nothing else running. No named reason, no run. A budget the run says can be lowered is lowered in the same session, from that run (`--update-budgets --from DIR`, which keeps the budgets measured higher), so an optimization's headroom never absorbs later growth. A timing past its ceiling - what we call tolerable - fails: a regression to fix, or a ceiling to raise with the user and its reason in the commit message. A timing that only drifted past its baseline is reported to the user, never chased in the recap.
3. **Ask yourself: "Are there more tests worth adding for the work that landed?"** Especially for compiler-side `DataFunction` assertions or snapshot tests for new ISF/runtime features. If yes, add them before wrapping the recap.

## 5. Code review

- Invoke the `/code-review` skill on the work done this session, in full: at the recap of one step of a multi-step plan, on that step's diff, while its context is fresh. Only a step that lays ground a later step replaces skips the polish.
- Then prompt the user to do their own pass of code review. You **MUST** stop and wait for the user to explicitly tell you they have finished their code review before continuing with the rest of the end-session-recap - unless the user's own rules say commits need no review, in which case the commit (below) replaces the wait.
- **While the user is reviewing (and may ask for changes), do NOT keep re-running the test suite or clippy.** It wastes minutes on a slow machine. Never run clippy during this phase. Only run tests if a change you just made has a reasonable chance of having broken them - otherwise leave verification for the single run at the end. The full tests + clippy pass happens once, after the user says they are done reviewing (see **Test sweep**, redo it if things have changed significantly).
- Once the user says they are done reviewing, and before that final tests + clippy pass, **format every changed Rust file** - this is the *only* point in a session where anything is formatted (`guidelines/GENERAL.md`). Three things this recipe gets right, all easy to break:
  - `--edition 2024` is required - bare `rustfmt` defaults to 2015, which mis-sorts imports and errors on let-chains.
  - **Never** fall back to `cargo fmt --all`: it formats all packages *and their local path-based dependencies*, which reformats the `src-external/` forks. If it happens, revert with `git -C src-external/<fork> checkout -- .`.
  - Run it from the **repo root**, not `src/`: git prints repo-root-relative paths whatever the cwd, so from `src/` none of them would resolve.

  ```bash
  { git diff --name-only --diff-filter=d HEAD -- '*.rs'; git ls-files --others --exclude-standard -- '*.rs'; } | sort -u | grep -v '^src-external/' | xargs -r rustfmt --edition 2024
  ```

## 6. Commit

Commit the session's work once the user's review is done and the final format, tests and clippy pass is green - or right away, when the user's own rules say commits need no review. Stage only the session's own files, with a gitmoji subject (`docs/Dev/gitmoji.md`); a fix for a user's report names its id (`/investigate-report`). The splits come after, each one a commit of its own made by `/split`.

## 7. Splits

Among the files this session created or grew substantially, find the `/split` candidates - judge with the same criteria as `/split` (multiple distinct concerns AND large enough that separating them would help a reader). Scope this to files this session actually touched; this is not a whole-repo sweep.

Run `/split` on each, without asking and without waiting for the user to validate the split, once the session's work is committed (**Commit**): a split is a structural move, so it lands on a clean working tree as a commit of its own, which `/split` makes, never tangled into the session's diff. Report what was split.

## 8. Changelog

Add what the session changed *for users* to `## Unreleased` in `CHANGELOG.md`, under `### All changes`, one line each with the emoji its legend gives (a new node, a fix, ...). Write for users, not developers: what they can now do or no longer suffer, not how. Skip whatever they can't notice - refactors, tests, CI, docs, internal tools. If the session changed something big enough to be a highlight of the next release, add a line under `### Highlights` too.

## 9. Order

Run the sections in this order:

1. **Compaction check**.
2. **Walk the session and classify findings**, dispatching each to its specialized command. Suggested order: post-mortems first (they reference the most context, easier while still fresh), then learnings, then dev docs, then obsidian-note, then todos-cleanup last (cleanup needs to know what landed).
3. **Test sweep** - run before documentation freshness so any test-driven follow-up tasks land in the dispatch pass on the next iteration.
4. **Documentation freshness check** - runs after dispatch so it sees any docs the dispatch added.
5. Direct edits: **Changelog**, anything that goes through the auto-memory system (`memory/MEMORY.md`), and any direct edits the specialized commands aren't responsible for.
6. **Code review**.
7. **Commit**.
8. **Splits** last - each lands as a commit of its own.

Overlap what doesn't share a resource: launch the test sweep's cargo commands in the background at the start, one after the other (never two cargo at once), and do the writing of steps 2, 4 and 5 while they run. Once the code review starts, fork the writing still left (a fork inherits this conversation, which the post-mortem and vault notes need) and triage the review meanwhile. The commit waits for both.

## 10. Tone

Be terse. The orchestrator's job is to *route*, not to write. When dispatching, pass the relevant context to the specialized command - don't restate its rules here.