# Comments - detailed quality rules

Not read while writing code - the always-on core (preserve existing comments, brevity, TODO tagging) lives in `GENERAL.md`. This file is applied strictly by the `/code-review` comment pass and read by `/dev-doc` before writing docs.

## Doc comments (`///`)

Doc comments describe *what* and *why*, not *how*. Implementation details go in regular comments (`//`) above the relevant code.

- **A `///` doc comment exists only to tell a caller something the name + types don't already say** - a gotcha, a limitation, a non-obvious contract/precondition, units, error conditions. If the name and signature fully convey the contract, write no doc comment at all: a comment that only restates the signature is worse than none. This is the rule for `pub` items in library crates too. Private items: same bar.
- **Lead with the non-obvious part - don't preface it with a sentence that re-states the name.** Drop the "Expand a single image call ..." opener and start at "Returns `None` when ...". The first words of the doc should be something the name didn't already tell the reader.
- **A doc is a full sentence, never a fragment continuing the item's name** - `/// The hash of its bytes`, not `/// Of its bytes` under `content_hash`. Where a hash's stability or the meaning of its equality matters (a stored hash, a key), say that: "Stable across runs and machines (`utils::StableHasher`): two files with the same bytes share it, whatever their path".
- **A doc that narrates what the function does earns nothing, even with a *why* mixed in** - if it reads as a walkthrough of the code's steps, strip it to the caller-facing contract or delete it outright. A *why* the caller doesn't need moves out of the `///`: to a `//` by the line it explains *only* when the code doesn't already make it obvious (external/domain knowledge the reader can't infer from the code); when the code itself shows the why, write nothing.
- **Don't name who uses the code** - "Used by Switcher on scene change", "called from the render loop", etc. The doc states the item's own contract; the caller list goes stale as call sites change and isn't something a caller needs. If a specific caller's need is the only reason a behavior exists, document the behavior, not the caller.
- **Keep doc comments concise - a sentence or two.** Design rationale, alternatives considered, and history ("the old code did X") do NOT belong in doc comments - they go in a post-mortem. Don't restate the rationale of a design in the doc comment of every field/function it touches; state the caller-facing contract and, if useful, link the post-mortem. When several items share a limitation, put it on the one they link to (e.g. the function), not duplicated on each.
- **Don't enumerate everything a function does in its doc comment** - give one representative example and "etc." (e.g. "Rename OpenGL spellings to Vulkan (`texture2D` -> `texture`, etc.)"). The exhaustive list lives in the code, where it can't drift out of sync.
- **No code extracts in doc comments** - don't paste type declarations or struct bodies into a `///` or `//!`; they go stale and force two copies to stay in sync. Name the type and let the reader open the source.
- **A caveat about what a function deliberately does *not* do belongs in the `///` doc when a *caller* needs to know it** - it's a limitation/contract they rely on (e.g. "`flip_y` does NOT flip `texture2DRect`; pixel-coord sampling is the caller's responsibility"). Only when the caveat matters solely to someone *editing* the function (a pure implementation note) does it go in a `//` comment inside instead. The test is audience, not "is it a caveat".

## Module docs (`//!`)

- **Each crate's entry point gets a `//!` block** (`lib.rs` for libraries, `main.rs` for apps) with one paragraph of orientation: what the crate or app is for, the main entry point or pattern, optional pointer to a relevant Post-Mortem - and nothing more. Not a usage / how-to-run guide, and not a feature or per-section rundown that duplicates the comments living next to the code.
- **A non-entry module `//!` is optional and must earn its place** - say what the module is for conceptually, or surface a non-obvious relationship the code doesn't show (e.g. "generic compat lives in `glsl_utils::apply_foreign_glsl_fixes`"), and nothing more. Never list the module's own items or restate what each does - the code is that listing. Post-mortem pointers belong on the relevant function, not duplicated in the module header. If there's nothing to add beyond what the items already show, write no `//!` at all.

## Gotchas

- **Never start a wrapped doc-comment line with `- `.** Rustdoc parses the block as markdown, so a continuation line beginning with a dash becomes a list item and `clippy::doc_lazy_continuation` fires. It bites when a mid-sentence em-dash-style aside happens to wrap onto its own line - reword or move the dash off the line start.

## Regular comments (`//`)

- Section-level comments explaining big blocks are welcome (e.g. "Execute all nodes in topological order")
- Comment placement: a comment explaining *why* a specific line is the way it is (an annotation on that line) goes to the right of it. A comment explaining *what* the following code does (introducing a block) goes on its own line above.

## Post-mortem citations

- **Always cite a post-mortem by filename in backticks, never by bare number** - `` `21-ISF Image Sampling Macro Expansion.md` ``, not "post-mortem 21". Applies everywhere: `//` comments, `///` docs, `//!` blocks, and AGENTS.md itself. The name survives renumbering and is grep-able; a bare number is neither.
  - **Write the filename out in full every time - never elide the title to `NN-....md`**, not even for a second reference to one already named in the same paragraph. An elided citation can't be resolved by a reader, found by grep, or checked by the script below. (Note this bullet spells its own counter-example with letters, so that the checker doesn't read it as a real citation.)
  - Because many post-mortems are named after a type (`85-IrGraph and OpList.md`), a whole-word rename of that type (`IrGraph` -> `LoweredGraph`) silently rewrites the *citation* inside comments too, breaking the link to the actual (unrenamed) file - the file itself is a historical record and is not renamed. Nothing compiles or tests these strings, so **run `python scripts/check_post_mortem_citations.py` after any sweeping rename** (CI runs it too).
