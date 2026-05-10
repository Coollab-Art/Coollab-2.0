---
description: Create or edit developer documentation in docs/Dev/Code Structure/. Use this when documenting how a subsystem is organized, how data flows, or how a module is structured.
---

## What goes here

- How a subsystem is organized: which crates, which files, who owns what.
- How data flows between components (e.g. UI -> Compiler -> Runtime).
- How a module is structured: key types and what they're for, traits and their contracts, important methods on those traits.
- Architectural patterns the project uses (e.g. the Desc pattern, version-based caching, lazy GPU upload).
- Cross-references to post-mortems for the *why* of design decisions.

## What does NOT go here

For every section you're tempted to write, ask: *"Is this an architectural explanation, or is it something else?"* If something else, redirect:

| Type of content                                                            | Where it actually belongs                                                                          |
| -------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------- |
| Decision record (alternatives considered, what we chose, why we rejected) | `Post-Mortems/` - run `/post-mortem`                                                              |
| Coding rule, naming convention, style guideline                            | Project `CLAUDE.md` - run `/learnings`                                                            |
| Surprising library behavior, hidden invariant, gotcha                      | `## Gotchas` section of project `CLAUDE.md` - run `/learnings`                                    |
| TODO or HACK tied to a specific line or block of code                      | Add a `// TODO` or `// HACK` comment in the source file itself                                   |
| TODO, future work, idea-for-later, open question (not tied to one specific spot in the code) | `Obsidian-Vault/Coollab/` - run `/obsidian-note`                                                  |
| Operational / how-to ("how to run X", "how to build Y")                    | Edit (or create) a `README.md` colocated with the tool or script                                   |

If you spot one of those, redirect - don't write to `docs/Dev/Code Structure/`.

## Style

- **No code extracts of type declarations or struct bodies.** They go stale fast and force you to keep two copies in sync. Mention type names instead and let the reader open the source. A short snippet is fine when illustrating *usage* of an API, but not for documenting types.
- **Prose for flow, bullets for enumerations.** When explaining how something works step by step, use prose. When listing key files, key types, or members of a category, use bullets.
- **Cross-link to post-mortems** with the filename in backticks (e.g. `27-Wgpu Error Handling.md`) when a section's design rationale lives there. Don't repeat the rationale - just point.
- **Reference files with relative paths** (e.g. `runtime/src/midi.rs`, or `[runtime/src/gpu/](runtime/src/gpu/)` for folders).
- **Title case in filenames** with a concrete topic, no filler words (mirrors the Post-Mortem and Obsidian conventions):
  - `MIDI Controller.md`, **not** `MIDI Controller Architecture.md`
  - `Audio Capture.md`, **not** `Audio Capture System.md`
  - Keep a suffix only when the prefix alone would be too generic.

## Determining the target file

1. Read `docs/Dev/Code Structure/` and identify the file whose topic best matches the content.
2. Most architecture content lives in `README.md` under the appropriate `##` or `###` section. Add to existing sections when the topic fits one.
3. Create a new file only when the topic is large enough to deserve its own page and doesn't fit cleanly under any existing section. When in doubt, ask the user.

## Adding to an existing file

- Find the right section. Read surrounding sections to keep heading structure consistent (e.g. `### Subsystem Name` for a peer of other subsystems, `### Subsystem Name - Aspect` for a sub-topic).
- Don't reflow or restructure unrelated sections.
- Match the file's existing voice and density.

## Creating a new file

- File name: title case, concrete topic, `.md` extension.
- Open with an `# H1 Title` matching the topic.
- Drop into prose or a brief overview, then `##` sections for each angle.
- Link to it from `README.md` if it's a subsystem that the README's overview should mention.

## After writing

Tell the user which file was updated and what was added (e.g. "Added a `### NDI Output` section to `docs/Dev/Code Structure/README.md` describing the dynamic loading and async readback flow"). Mention any cross-links you made (to post-mortems or other docs).
