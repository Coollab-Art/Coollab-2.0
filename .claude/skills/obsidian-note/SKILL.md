---
description: Append new ideas, TODOs, plans, or research notes to the Obsidian vault.
---

## Scope of this command

The vault is for **open** content (Obsidian = open questions / ideas / TODOs / research; post-mortems = settled decisions):
- Ideas, TODOs, plans, future work
- Research / investigation notes (even when no decision is yet made)
- Alternatives still being weighed - you haven't settled on one yet. Once the decision is settled it goes to a post-mortem (run `/post-mortem`), even if the work isn't implemented yet.
- A TODO to *implement* a settled-but-not-yet-built decision - the rationale + rejected alternatives live in the post-mortem; the vault keeps a short TODO (pointing at it) so the pending work is tracked.
- Open questions

If the content is actually:
- A **TODO or HACK tied to a specific line or block of code** ("this should use X eventually", "we're working around Y here"), it belongs as a `TODO` or `HACK` comment right there in the source - don't put it in the vault.
- A **coding rule** ("always use X type for Y", "prefer A over B"), or a **gotcha / "thing we learned"** (surprising library behavior, hidden invariant, non-obvious failure mode), it belongs in the `guidelines/` folder. Run `/learnings` instead.
- An **architectural explanation** of how a subsystem is organized, it belongs in a crate's `lib.rs` `//!` block, a co-located `README.md`, or as a doc comment on the relevant type/trait. Run `/dev-doc` instead.
- A **decision's rationale** (alternatives considered, what we chose, why) belongs in a post-mortem - run `/post-mortem`. (If it's settled but not yet implemented, the post-mortem holds the rationale *and* the vault keeps a TODO to implement it - see above; don't put the rationale in the vault.)

If you spot one of those in the user's input, redirect them - don't write to the vault.

## Picking the target file

1. Read `obsidian-vault/Coollab/` and identify the file whose topic best matches the content. Match by topic, not just filename - a webcam idea goes in a webcam-related note if one exists; an ISF refactor idea goes under [[ISF]]; general roadmap items go in `Roadmap Dev.md`. Most ideas land in a file named after the feature they're about, or get their dedicated file if it's an important idea that we might want to reference via wikilinks in other files.
2. **Keep files focused.** Big subsystem files (e.g. `Compiler.md`, `Runtime.md`) are for *generic* behavior of that subsystem only. If your content is about a specific sub-behavior, prefer creating a dedicated file with a `[[Compiler]]` (or whichever parent) wikilink back, rather than dumping it in the parent file.
3. When creating a new file, follow the vault's naming style:
   - Concrete topic, no filler words ("Webcam.md" not "Webcam Support.md", "Switcher Node.md" not "Switcher Node Architecture.md").
   - **Prefer the shortest evergreen form** - for concept-hub notes that other notes will wikilink to, drop descriptive suffixes when the bare noun is unambiguous ("Command.md" not "Command System.md", "Plugin.md" not "Plugin System.md"). Matches the existing pattern of "Variable.md", "Compiler.md", "Runtime.md", "Layer.md".
   - **Singular** over plural ("Plugin.md" not "Plugins.md") - matches the existing concept-hub notes.
4. **Design friction goes under what caused it**, not under what you happened to be building - a `DataGraph` API that fought you belongs with [[Compiler]], even when you met it while writing UI. That is what makes it findable by whoever redesigns that area.
5. If the user explicitly names a target file, use it.

## Writing style

The vault uses **plain `-` bullets**, not `- [ ]` checkboxes. Done items get hard-deleted, so checkboxes are unnecessary. Conventions:
- Plain `-` bullets, indented with tabs for nesting
- `[[wikilinks]]` when referencing other notes in the vault - make cross-links wherever relevant
- **Create stub wikilinks freely** for important concepts even when the target file doesn't yet exist (e.g. `[[Resolume]]`, `[[Lua]]`, `[[NDI]]`). Stubs anchor future notes and surface concept clusters in Obsidian's graph view.
- **Don't rename wikilinks with aliases** (`[[Foo|bar]]` syntax). Use the existing target name as-is even if it makes the sentence a bit awkward - keeps backlink searches and graph labels consistent.
- Plain `?` at the end of a sentence for open questions. Never use `❔` - that emoji is reserved for filenames where `?` is not a legal character (e.g. `Being Open-Source❔.md`)
- `=> NO, [reasoning]` pattern when capturing rejected ideas
- Match the existing voice of the target file (concise). Write new content in English even when a note has legacy French content - we're converging to English-only over time.

## Never record shipped work

The vault holds **only what is still open**. Never write a "Status: X shipped" section, a changelog of what landed, or a summary of how something was built - not even as context for the items that remain. When work completes, hard-delete the bullets it closed and leave the still-open ones; what shipped is recorded by the code and its post-mortem. If an open item needs to reference completed work, cite the post-mortem in one clause rather than describing it.

## Append-only

- Never reflow or restructure existing content while in there.
- Never delete or modify existing bullets - that's `/todos-cleanup`'s job.
- If you're creating a new file: **do not** start it with an H1 of the file's name (Obsidian already shows the filename as the title). Drop straight into the bullets, or use an opening prose line if context is needed. Use `## ` headings only for genuine sub-sections within the note.