---
description: Consider whether an oversized source file deserves to be split, identify cohesive chunks, and fold them into a folder named after the file (mod.rs re-exporting a small public surface, implementation details private). Applies the split and reports it, without waiting for a validation.
---

Target file: `$ARGUMENTS` if given; otherwise the file in focus (IDE-open file, or the file just discussed/edited). If ambiguous, ask which file.

Run on a clean working tree, so the move lands as its own reviewable commit instead of tangling into unrelated changes. On a dirty tree, commit the session's work first through `/end-session-recap`, or stop and report that the tree is dirty.

## 1. Decide whether it deserves a split

Read the whole file and judge. A file is a split candidate when BOTH hold:
- It carries **multiple distinct concerns** (separate clusters of types/functions that don't share much state and read as different responsibilities), AND
- It is large enough that the separation would actually help a reader navigate. Line count is a loose signal, not a rule - a long file that is one tight algorithm should stay whole; a medium file gluing three unrelated subsystems is a candidate.

If it doesn't qualify, STOP and report why (e.g. "single cohesive concern", "already small", "the apparent chunks are too entangled to separate cleanly"). Don't split for the sake of it.

## 2. Identify the chunks

Map the file into candidate chunks - clusters of items (types + their impls + helpers) that belong together. For each chunk note:
- Its responsibility in a few words.
- Which items are **public** (re-exported / used outside the file) vs **private** (only used within the file).
- Its rough size and how entangled it is with the others (shared private state, tight call cycles).

A chunk is worth extracting only if it is **substantial and cohesive** AND **separable without dragging half the file with it**. Tiny helpers, or clusters welded to the rest by shared mutable state, stay put - merge them into the chunk they serve or leave them in `mod.rs`. Note any chunk you considered and rejected, with the reason.

## 3. Choose the layout

Default to the folder pattern from `guidelines/GENERAL.md` (see `compiler/src/shader_interface/` and `post-mortems/78-ISF Compiler Split.md`):

- Create a folder named after the file: `foo.rs` -> `foo/`, with `foo/mod.rs`.
- Each extracted chunk becomes a private `foo/chunk_name.rs`, declared `mod chunk_name;` in `mod.rs`.
- `mod.rs` re-exports only the public surface via `pub use chunk::{...}` (or `pub use chunk::*;` to flatten when the submodule name adds no disambiguation - follow the "Flatten submodules" rule in `guidelines/GENERAL.md`).
- `mod.rs` gets a `//!` block only when it earns one (`guidelines/comments.md`): at most one sentence on what the cluster is for, never a rundown of its submodules nor a repeat of the main type's doc. Keep glue/shared private helpers that everything uses directly in `mod.rs`.
- The parent module's declaration is unchanged conceptually: `mod foo;` still resolves to `foo/mod.rs`. Keep it `pub mod foo;` vs `mod foo;` exactly as it was before.

Edge case: if the chunks are genuinely **independent** helpers (not a small-public-API cluster), `guidelines/GENERAL.md` prefers **flat sibling files** at the crate root over a folder. Pick the layout that fits and say why in the report. If the file already sits in a folder of sibling files (several `impl` blocks of one type, like `editor_state/`), the chunk becomes one more sibling there.

## 4. Apply

Don't ask for confirmation: apply the split, then report it.
- Create the folder and move each chunk's code into its file, preserving comments, `// TODO`/`// HACK` markers, and `use` statements (re-derive each file's imports; don't drop any).
- Write `foo/mod.rs` with the `mod` declarations and `pub use` re-exports.
- Delete the original `foo.rs`.
- Fix imports across the crate only if a path actually changed. If you flattened the namespace correctly, external call sites should not need edits - verify with a grep for the moved items.
- `cargo build` from `src/` and resolve warnings the move introduced. Run the test suite only if the split could affect behavior (it normally shouldn't - a pure code move).
- Commit the split on its own: stage only the files it moved, with a `🚚` subject.

## 5. Report

- The verdict and chunk map (chunk -> responsibility -> public items -> target file).
- The resulting folder tree and the `mod.rs` re-export block.
- Anything deliberately left in `mod.rs` and any chunk rejected as not-worth-it.

## What /split does NOT do

- It does not rewrite or refactor logic - it's a move. Behavior must be identical. If a chunk needs cleanup, that's `/simplify` afterwards.
- It does not split non-code prose files (post-mortems, vault notes have their own conventions - `/post-mortem` covers post-mortem splitting).
- It does not invent new public API - re-export exactly what was public before.