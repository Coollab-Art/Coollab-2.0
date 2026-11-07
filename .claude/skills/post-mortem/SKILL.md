---
description: Rules and conventions for creating or editing files in `post-mortems/`. Invoke this before writing or modifying any post-mortem.
---

A post-mortem records a **settled** hard decision - what we chose, what alternatives we considered, and why we rejected them. The work need not be shipped: a decision that is firmly made belongs here while the rationale is fresh, even when a different agent will implement it later. The line is **settled vs open**, not shipped vs unshipped - if the question is still open (still leaning, still researching, a TODO, an idea), it belongs in the Obsidian vault, run `/obsidian-note` instead. Future ideas, plans, research, and gotchas all belong elsewhere (see "What does NOT go in a post-mortem" below).

When a post-mortem records a decision that is **not yet implemented**, mark it design-time at the top (e.g. `*Status: decided, not yet implemented*`) and reconcile it if the implementation later forces a change - the record must never drift from what shipped. Also leave a TODO in the Obsidian vault (run `/obsidian-note`) so the pending work isn't forgotten: the post-mortem holds the rationale + rejected alternatives, the vault TODO (pointing back at it) tracks the thing still to build.

## Worth writing? The bar

A post-mortem exists so a future agent doesn't re-propose a rejected alternative or "fix" a deliberate choice. Before writing anything, apply this test:

- **At least one rejected alternative must be one a competent future agent would plausibly propose.** If every alternative was obviously worse - no genuine contest - skip the post-mortem entirely. A decision without a contest doesn't need a record.
- If the session's only durable output is a gotcha or coding rule, route it via `/learnings`; if it's an explanation of how the code works, `/dev-doc`. If nothing survives the bar, write nothing.

IMPORTANT: First check if the conversation was compacted (look for a summary message mentioning compaction or a transcript file path). If so, read the full transcript JSONL file (path is in the summary message) using Read and Grep tools (NOT Python/Bash - the file is plain text, one JSON object per line). Use Grep to search for key discussion topics, alternatives, and our quotes (`"role":"user"` and `"role":"assistant"` lines). Read with offset/limit for context around matches. Compaction loses details that are critical for accurate post-mortems.

## Location and naming

- Post-mortems live in `post-mortems/` at the repo root.
- Filename format: `N-Topic.md` where `N` is the next sequential number across the whole folder.
- The date goes at the top of the document as an italic line under the H1 title (e.g. `*2026 April 29*`), **not** in the filename.
- Don't include filler words like "support", "implementation", "architecture", "refactoring" in the name. Name post-mortems after the concrete thing worked on:
  - `ISF Audio.md`, **not** `ISF Audio Support.md`
  - `Switcher Node.md`, **not** `Switcher Node Architecture.md`
  - Keep a suffix only when the prefix alone would be too generic (e.g. `UI Framework Evaluation.md` stays - `UI Framework.md` alone wouldn't say what the doc is for).

## One topic per file

A single session can produce more than one post-mortem. If the work touched two (or more) genuinely unrelated topics that each have their own decisions and alternatives, write a separate file for each — don't bundle them. The test: would a future reader looking for the decision on topic B think to open a file titled after topic A? If no, split. Example: shipping a compiler refactor and incidentally deciding how benchmark caches reset = two post-mortems, not one big file with a benchmark section tacked on.

## Match the format of existing post-mortems

Before writing, read the most recent one or two files in `post-mortems/` and mirror their shape. The established format is a short problem-stating intro paragraph under the title/date, then the decisions - most often as a `## Alternatives considered` section of bold-lead paragraphs (`**Decision, framed as the choice or the X-vs-Y.** ...`). Don't invent a new structure (a flat list of findings, a feature changelog, nested bullets) when the siblings share one.

## What goes in a post-mortem

A post-mortem captures **one** kind of content:

- **Hard decisions** - alternatives considered and rejected, and why we chose what we chose. The investigation behind a decision is part of it: what we measured, tried or found that made one option win (why the fix for a library trap has the shape it has, while the guideline keeps only the trap and the rule). Don't be verbose or bullshit, only list the pros and cons that actually truly matter, and if there are none it's okay to not write anything. We want a complete list of all the things we discussed and agreed upon. Don't invent new things after the fact. Also sometimes keep quotes of the things the user has said on those topics (but only in the rare cases when it was a long thought, and only when it adds something compared to what you already wrote).

That's it. If a section isn't a decision record, it doesn't belong here.

## What does NOT go in a post-mortem

For every section you're tempted to write, ask: *"Is this a decision record?"* If no, it doesn't belong. The destinations for non-decision content:

| Type of content                                                                                   | Where it actually belongs                                                                                        |
| ------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------- |
| TODO or HACK tied to a specific line or block of code                                             | Add a `// TODO` or `// HACK` comment in the source file itself                                                   |
| TODOs, future work, unfinished ideas, notes-for-later (not tied to one specific spot in the code) | `obsidian-vault/Coollab/` - run `/obsidian-note` to add                                                          |
| Research while the question is still open (comparing libraries before picking one)                | `obsidian-vault/Coollab/` - run `/obsidian-note` to add. Once the question settles, the findings that justify the choice move into the post-mortem with it, and the vault note shrinks to a pointer |
| Coding rule we want to follow, OR surprising behavior of external code                            | the `guidelines/` folder (right file/subsection, or a `## Gotchas`) - run `/learnings` to add                    |
| An invariant our own type owns                                                                    | The `///` on that type - run `/dev-doc` to add                                                                   |
| Architecture / code-structure explanation                                                         | Crate `lib.rs` `//!`, co-located `README.md`, or doc comments on the relevant type/trait - run `/dev-doc` to add |
| Feature inventory ("here's everything that was added")                                            | Drop entirely - the code is the inventory                                                                        |
| Operational/how-to ("how to run X", "how to update Y")                                            | Edit (or create) a `README.md` colocated with the tool or script                                                 |
| Restatement of what the code does                                                                 | Drop entirely - read the code                                                                                    |

## Editing an existing post-mortem

When a later decision invalidates a **decision record** in an existing post-mortem, don't delete the old text. Wrap the now-wrong sentences (or paragraphs, or bullets) in `~~strikethrough~~` and add the new text immediately after, citing the post-mortem that supersedes it, so a reader can chase the chain forward. A post-mortem is a record of what was decided at a point in time; deleting old conclusions erases the history that makes the record useful.

When a new decision replaces the architecture or design an **entire** old post-mortem describes, don't strikethrough the whole file - add one italic banner line directly under the old file's date: `*Superseded by [N-Topic.md](N-Topic.md) - describes the old X architecture.*` The old text stays intact below.

## Self-check before saving

Run through every section and ask:
1. Does the file pass the bar - at least one rejected alternative a competent future agent would plausibly propose? If not, don't save it.
2. Is every section a decision record (alternatives, trade-offs, what we chose, why)? If not, drop it or send it to the right destination via the table above.
3. Does this decision obsolete an earlier post-mortem? Grep `post-mortems/` for the key types/terms being replaced, and add the superseded banner to the files it kills.
4. Does the structure mirror the most recent post-mortems (intro + decision-framed paragraphs), not a new ad-hoc shape?
5. Is the H1 title concrete (not generic, no filler words)?
6. Is the date present as an italic line directly under the H1?
7. Is the filename `N-Topic.md` with the next sequential N?
8. If the decision isn't implemented yet, is it marked design-time at the top (to be reconciled when the code lands)?

If any answer fails the test, fix before saving.

## After writing the post-mortem

If the decision is already implemented, go through the code and add comments referencing this post-mortem in all the relevant places (DON'T add references in code in the `src-external/` folder). For a design-time post-mortem (not yet implemented), there's no code to annotate yet - add those references when the work lands.
