---
description: Record things we learned in project CODING_GUIDELINES.md - coding rules we want to follow, or surprising library behavior we have to work around. Routes between Coding Guidelines subsections and the Gotchas section.
---

The coding rules and gotchas live in `CODING_GUIDELINES.md` (auto-loaded into context via `@CODING_GUIDELINES.md` in `AGENTS.md`). That file is the destination for everything below.

## Routing: rule or gotcha?

Two flavors, both written to `CODING_GUIDELINES.md` but to different sections:

- **Coding rule we want to follow** - style, naming, error handling, type choice, code organization, Rust-specific patterns. Triggers: "we should always do X", "prefer A over B", "avoid Y". Goes in the relevant subsection of `## Coding Guidelines`.
- **Surprising external behavior we have to work around** - library quirks, hidden invariants, non-obvious failure modes. Triggers: "library Z does this surprising thing", "this API panics if", "this pattern requires X". Goes in `## Gotchas`.

When ambiguous (a rule whose existence is justified by an external quirk), surface to the user and let them decide.

## Boundary-defense redirects

If the input doesn't actually fit either flavor:
- **User-specific** (only matters to this developer + Claude, not other developers) -> apply the auto-memory rules from the system prompt to add an entry to `memory/MEMORY.md`.
- **Workflow-specific** (only relevant during code review, PR creation, post-mortem writing, etc.) -> edit the relevant slash-command file directly (e.g. `.claude/commands/code-review.md`).
- **Idea / TODO / "we should later"** that isn't a settled rule yet -> run `/obsidian-note`.
- **Decision record** (alternatives considered + rationale) -> run `/post-mortem`.
- **Architectural explanation** of how a subsystem is organized (data flow, key types, module structure) -> run `/dev-doc` (it routes to a crate's `lib.rs` `//!` block, a co-located `README.md`, or a doc comment on the relevant type/trait).

If you spot one of those, redirect - don't write to `CODING_GUIDELINES.md`.

## Picking the section (rule flavor)

Read the existing `CODING_GUIDELINES.md` and pick the subsection of `## Coding Guidelines` the rule belongs in. Creating a new subsection is fine, and encouraged when the rule doesn't fit any existing one.

## Duplicate check

Before adding, grep `CODING_GUIDELINES.md` for related entries:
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

## Section-split rule for Gotchas

If the Gotchas section is getting too large to scan after this addition, propose splitting it into a separate file (e.g. `docs/Dev/Gotchas.md`) and linking from `CODING_GUIDELINES.md`. Don't do it silently - surface to the user.

## After adding the rule

Ask the user if they want a pass over the whole codebase to apply the new guideline retroactively. Existing violations get surfaced and fixed in one go, before they drift further. Phrase the offer concretely - mention where you'd look and roughly how much would change.