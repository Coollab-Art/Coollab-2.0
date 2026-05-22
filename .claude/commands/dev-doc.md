---
description: Create or edit developer documentation. Routes content to its canonical home - crate `lib.rs` `//!` blocks for Rust crates, co-located `README.md` for non-Rust subsystems, doc comments on individual types/traits.
---

## Scope

`dev-doc` writes one of three narrow things:

1. **Crate orientation** - one paragraph in the crate's entry point `//!` (`lib.rs` for libraries, `main.rs` for apps): what the crate or app is for, the main entry point or pattern, optional pointer to a Post-Mortem. Short. No file listings, no struct walks, no per-type descriptions.
2. **Subsystem orientation** - same shape, for non-Rust subsystems: a paragraph at the top of `README.md` at the dir root.
3. **Type / trait / function contract** - a `///` doc comment describing what callers can rely on.

If you find yourself writing more than a paragraph in any of these, the content probably belongs in a Post-Mortem (design rationale) or AGENTS.md (coding rule). See the project doc-comment rules in `AGENTS.md` (Coding Guidelines / Code organization) for style and frequency.

## What does NOT go here

| Type of content                                                                           | Where it actually belongs                                                       |
| ----------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------- |
| Decision record (alternatives considered, what we chose, why we rejected)                 | `post-mortems/` - run `/post-mortem`                                            |
| Coding rule, naming convention, style guideline                                           | Project `AGENTS.md` - run `/learnings`                                          |
| Surprising library behavior, hidden invariant, gotcha                                     | `## Gotchas` section of project `AGENTS.md` - run `/learnings`                  |
| TODO or HACK tied to a specific line or block of code                                     | Add a `// TODO` or `// HACK` comment in the source file itself                  |
| TODO, future work, idea-for-later, open question (not tied to one specific spot)          | `obsidian-vault/Coollab/` - run `/obsidian-note`                                |
| Operational / how-to ("how to run X", "how to build Y")                                   | Edit (or create) a `README.md` colocated with the tool or script                |
| File listing, struct field walk, per-phase code walk                                      | Nowhere - the code is the listing. Read the file.                               |
| Per-feature data flow ("when the user clicks X, then Y, then Z")                          | Usually a Post-Mortem - run `/post-mortem`                                      |
| "How a module is structured: key types and what they're for"                              | The `///` doc comments on each of those types                                   |

If you spot one of those, redirect.

## Determining the target

Walk down this list; stop at the first match:

1. **Is the content about a single Rust crate** (library or app — purpose, entry points, main pattern, what callers should know)? -> Write or edit the `//!` block at the top of the crate's entry point: `lib.rs` for libraries, `main.rs` for apps. Don't create a `README.md` in a Rust crate - splits the doc home in two.
2. **Is the content about a non-Rust subsystem** that has its own directory? -> Write or edit `README.md` at the root of that directory.
3. **Is the content about a specific type, trait, function, or method**? -> Write or edit the `///` doc comment on that item (in the source file). For traits, document each method's contract on the method itself; for enums, document each variant.
4. **Is the content genuinely cross-cutting** and doesn't belong to any one directory? -> **Stop and ask the user.** Describe what you have and where you considered putting it. The fallback location is intentionally undefined - we'd rather decide case-by-case than let an escape hatch grow into a centralized doc folder.

## Style

Length and contract-vs-implementation rules live in `AGENTS.md` (Coding Guidelines / Code organization) - follow them. The conventions specific to writing docs:

- **No code extracts of type declarations or struct bodies.** They go stale fast and force you to keep two copies in sync. Mention type names instead and let the reader open the source.
- **Cross-link to post-mortems** with the filename in backticks (e.g. `27-Wgpu Error Handling.md`) when an item has non-trivial design rationale. Don't repeat the rationale - just point.
- **Reference files with relative paths** (e.g. `runtime/src/midi.rs`).

## After writing

Tell the user which file was updated and what was added (e.g. "Added a paragraph to the `//!` block in `runtime/src/lib.rs`" or "Added a `///` doc comment on `RuntimeNode::version()`"). Mention any cross-links you made to post-mortems.
