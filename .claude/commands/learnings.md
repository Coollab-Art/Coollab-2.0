---
description: Record things we learned in the project coding guidelines - coding rules we want to follow, or surprising library behavior we have to work around. Routes between the main guidelines and the subsystem deep-dive files.
---

The coding rules and gotchas live in the `guidelines/` folder: `0-main-guidelines.md` is always-on (auto-loaded via `@guidelines/0-main-guidelines.md` in `AGENTS.md`); the numbered files are on-demand subsystem deep-dives. That folder is the destination for everything below.

## Routing: rule or gotcha?

Two flavors:

- **Coding rule we want to follow** - style, naming, error handling, type choice, code organization, Rust-specific patterns. Triggers: "we should always do X", "prefer A over B", "avoid Y". Goes in a `## Coding Guidelines` subsection (main file) or the rules section of an area file.
- **Surprising external behavior we have to work around** - library quirks, hidden invariants, non-obvious failure modes. Triggers: "library Z does this surprising thing", "this API panics if", "this pattern requires X". Goes in a `## Gotchas` section.

When ambiguous (a rule whose existence is justified by an external quirk), surface to the user and let them decide.

## Routing: which file?

- **Cross-cutting** (applies to nearly any code, not tied to one subsystem) -> `0-main-guidelines.md`.
- **Subsystem-specific** -> the matching area file:
  - compiler / IR / graph (pins, ops, versioning, node creation) -> `1-ir-architecture.md`
  - runtime (GPU, video, execution, output, render loop) -> `2-runtime.md`
  - shader compilation (GLSL AST, naga reflection, Y-flip) -> `3-glsl.md`
  - build tooling / CI (cargo wrappers, build scripts, sccache, GitHub Actions) -> `5-build-ci.md`
- **Comment quality** (doc comments, `//!` blocks, placement, post-mortem citations) -> `4-comments.md`. Only the write-time core (preserve existing comments, brevity, TODO tagging) stays in `0-main-guidelines.md`.
- If a rule/gotcha is subsystem-specific but no area file fits, surface to the user - a new area file may be warranted.

## Boundary-defense redirects

If the input doesn't actually fit either flavor:
- **User-specific** (only matters to this developer + Claude, not other developers) -> apply the auto-memory rules from the system prompt to add an entry to `memory/MEMORY.md`.
- **Workflow-specific** (only relevant during code review, PR creation, post-mortem writing, etc.) -> edit the relevant slash-command file directly (e.g. `.claude/commands/code-review.md`).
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
- Stay terse. Gotchas are reference material; readers skim until they find theirs.

## Keeping the always-on file lean

`0-main-guidelines.md` is loaded every session, so guard its size. If an addition is subsystem-specific, route it to an area file rather than the main one. If a `## Gotchas` or rule section in any file grows too large to scan, propose splitting off a new area file (and adding a pointer from `0-main-guidelines.md`) - surface to the user, don't do it silently.

## After adding the rule

Ask the user if they want a pass over the whole codebase to apply the new guideline retroactively. Existing violations get surfaced and fixed in one go, before they drift further. Phrase the offer concretely - mention where you'd look and roughly how much would change.
