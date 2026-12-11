---
description: Record things we learned in the project coding guidelines - coding rules we want to follow, or surprising library behavior we have to work around. Routes between the main guidelines and the subsystem deep-dive files.
---

The coding rules and gotchas live in the `guidelines/` folder: `GENERAL.md` is always-on (auto-loaded via `@guidelines/GENERAL.md` in `AGENTS.md`); the other files are on-demand subsystem deep-dives. That folder is the destination for everything below. Each fact has one home - the table in `guidelines/README.md` says which; when a fact's home is elsewhere, link to it rather than restating it.

## First: can a check enforce it?

Prose is what is left when nothing else can enforce a rule. Before writing one, take the highest of these that can:

1. **The type system** - make the mistake impossible to write (a typestate, a newtype, a non-`Option` parameter).
2. **A clippy lint** - a built-in one in `[workspace.lints.clippy]` (`src/Cargo.toml`), or `disallowed-methods` / `-macros` / `-types` in `clippy.toml`, with a `reason` pointing at the guideline. Catches humans, agents and CI, and shows in the editor.
3. **A script in `scripts/`, run by CI** - for repo-wide facts clippy can't see (citations, registries, file layout).
4. **A Claude hook** (`.claude/hooks/`) - only for agent behavior: shell commands, git, how files get written. It never runs for a human or in CI, so a rule about code doesn't belong here.

Test a check against the cases it must and must not catch before adding it: one that fires on legitimate code trains everyone to silence it. When a check exists, the guideline shrinks to the rule and "enforced by X" - or disappears, if the check's message says it all.

## Routing: rule or gotcha?

Two flavors:

- **Coding rule we want to follow** - style, naming, error handling, type choice, code organization, Rust-specific patterns. Triggers: "we should always do X", "prefer A over B", "avoid Y". Goes in a `## Coding Guidelines` subsection (main file) or the rules section of an area file.
- **Surprising external behavior we have to work around** - library quirks, non-obvious failure modes of code we don't own. Triggers: "library Z does this surprising thing", "this API panics if". Goes in a `## Gotchas` section.
  - It must pass the bar in `guidelines/README.md` (silent, misleading, wrong obvious fix, or destructive); one whose error message already says what to do is not written down at all.
  - An invariant of **our own** code is not a gotcha: it goes on the type that owns it, via `/dev-doc`. The exception is an invariant broken in *new* code far from its owner ("a new texture write path must regenerate mipmaps"): a one-line gotcha pointing at the owner, which holds the full statement.

When ambiguous (a rule whose existence is justified by an external quirk), surface to the user and let them decide.

## Routing: which file?

- **Cross-cutting** (applies to nearly any code, not tied to one subsystem) -> `GENERAL.md`.
- **Subsystem-specific** -> the matching area file:
  - compiler / IR / graph (pins, ops, versioning, node creation) -> `ir-architecture.md`
  - runtime (GPU, video, execution, output, render loop) -> `runtime.md`
  - shader compilation (GLSL AST, naga reflection, Y-flip) -> `glsl.md`
  - build tooling / CI (build scripts, the native libraries we ship, GitHub Actions) -> `build-ci.md`
  - the `editor` app (widgets, docking, node graph, commands) -> `editor.md`
  - the `tests` app (TDD workflow, shaping a test, references) -> `testing.md`
  - the `tasks` package and anything that completes later -> `tasks.md`
- **Comment quality** (doc comments, `//!` blocks, placement, post-mortem citations) -> `comments.md`. Only the write-time core (preserve existing comments, brevity, TODO tagging) stays in `GENERAL.md`.
- If a rule/gotcha is subsystem-specific but no area file fits, surface to the user - a new area file may be warranted.

## Boundary-defense redirects

If the input doesn't actually fit either flavor:
- **User-specific** (only matters to this developer + Claude, not other developers) -> apply the auto-memory rules from the system prompt to add an entry to `memory/MEMORY.md`.
- **Workflow-specific** (only relevant during code review, PR creation, post-mortem writing, etc.) -> edit the relevant skill directly (e.g. `.claude/skills/code-review/SKILL.md`).
- **Idea / TODO / "we should later"** that isn't a settled rule yet -> run `/obsidian-note`.
- **Decision record** (alternatives considered + rationale) -> run `/post-mortem`.
- **Architectural explanation** of how a subsystem is organized (data flow, key types, module structure) -> run `/dev-doc` (it routes to a crate's `lib.rs` `//!` block, a co-located `README.md`, or a doc comment on the relevant type/trait).

If you spot one of those, redirect - don't write to the guidelines.

## Picking the section (rule flavor)

Read the destination file and pick the subsection the rule belongs in. Creating a new subsection is fine, and encouraged when the rule doesn't fit any existing one.

## Duplicate check

Before adding, grep the `guidelines/` folder for related entries:
- For rules: search for keywords from the rule (the type, the verb, the pattern name).
- For gotchas: search for the library/API/tool name.

If a similar entry already exists, propose extending it (a sub-bullet, a clarification, an updated example) instead of adding a separate bullet.

## Format

Match the existing style of each section.

**Rule flavor** - `## Coding Guidelines` subsections:
- `- **leading bold phrase** - explanation` style. One bullet per rule.
- Sub-bullets for examples or exceptions, indented with two spaces:
  - Example: `- e.g. \`encoder\` not \`enc\``
- Be concise. State the rule first; reasoning goes in the bullet only when non-obvious.

**Gotcha flavor** - `## Gotchas` section:
- `- **short name / library / API** - explanation`. Include a pointer to a post-mortem or design doc when one exists (e.g. `see \`27-Wgpu Error Handling.md\``).
- The trigger, the rule and the citation - nothing else. How it was found, source line numbers and the reasoning stay in the post-mortem. Readers skim until they find theirs.

## Keeping the always-on file lean

`AGENTS.md` and `GENERAL.md` are loaded every session, under a byte budget. Before adding to either, run `python scripts/report_auto_loaded_context.py`. When the addition would put them over:

- Rank the new entry *and* the existing ones by one test: is it needed by tasks in several areas, or can it be broken from anywhere? Move the least global ones - new or old - to their area file until the total is under budget, with a one-line pointer in `GENERAL.md` only if that area file isn't listed there yet. Do it without asking (moving a rule changes no behavior), and name every moved entry in the report so the user can veto it.
- When every entry passes the test, move nothing: propose raising `BUDGET_IN_BYTES` in the script, with the reason. Raising it is the user's call, never yours.

If a rule or `## Gotchas` section in an area file grows too large to scan, propose splitting off a new area file (and adding a pointer from `GENERAL.md`) - surface it to the user, don't do it silently.

## After adding the rule

Ask the user if they want a pass over the whole codebase to apply the new guideline retroactively. Existing violations get surfaced and fixed in one go, before they drift further. Phrase the offer concretely - mention where you'd look and roughly how much would change.
