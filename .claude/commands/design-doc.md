---
description: Rules and conventions for creating or editing files in `Design Docs/`. Invoke this before writing or modifying any design doc.
---

You are about to create or edit a design doc. Follow these rules:

IMPORTANT: First check if the conversation was compacted (look for a summary message mentioning compaction or a transcript file path). If so, read the full transcript JSONL file (path is in the summary message) using Read and Grep tools (NOT Python/Bash — the file is plain text, one JSON object per line). Use Grep to search for key discussion topics, alternatives, and our quotes (`"role":"user"` and `"role":"assistant"` lines). Read with offset/limit for context around matches. Compaction loses details that are critical for accurate design docs.

## Location and naming

- Design docs live in `Design Docs/` at the repo root.
- Filename format: `N-Topic.md` where `N` is the next sequential number across the whole folder.
- The date goes at the top of the document as an italic line under the H1 title (e.g. `*2026 April 29*`), **not** in the filename.
- Don't include filler words like "support", "implementation", "architecture", "refactoring" in the name. Name docs after the concrete thing worked on:
  - `ISF Audio.md`, **not** `ISF Audio Support.md`
  - `Switcher Node.md`, **not** `Switcher Node Architecture.md`
  - Keep a suffix only when the prefix alone would be too generic (e.g. `UI Framework Evaluation.md` stays — `UI Framework.md` alone wouldn't say what the doc is for).

## What goes in a design doc

A design doc captures three kinds of content, and only these three:

- **Hard decisions** — alternatives considered, pros and cons, why we chose what we chose. Don't be verbose or bullshit, only list the pros and cons that actually truly matter, and if there are none it's okay to not write anything. We want a complete list of all the things we discussed and agreed upon. Don't invent new things after the fact. Also sometimes keep quotes of the things the user has said on those topics (but only in the rare cases when it was a long thought, and only when it adds something compared to what you already wrote).
- **Research** — investigation findings that informed or may yet inform a decision, even when no choice was made.
- **Things we learned** — gotchas, lessons, surprising behavior of tools/libraries discovered during development.

## What does NOT go in a design doc

For every section you're tempted to write, ask: *"Is this a decision record, a research note, or a learning?"* If no, it doesn't belong. Specifically excluded:

| Type of content                                        | Where it actually belongs                                                                                         |
| ------------------------------------------------------ | ----------------------------------------------------------------------------------------------------------------- |
| Feature inventory ("here's everything that was added") | Drop entirely — the code is the inventory                                                                         |
| Change log ("here's what changed in this PR")          | The PR description                                                                                                |
| Operational/how-to ("how to run X", "how to update Y") | A `README.md` colocated with the tool or script                                                                   |
| TODOs, future work, unfinished ideas, notes-for-later  | `Obsidian-Vault/Coollab/` (don't edit, but tell the user that they might want to add or check things in Obsidian) |
| Restatement of what the code does                      | Drop entirely — read the code                                                                                     |

## Self-check before saving

Run through every section and ask:
1. Does this section capture a *decision*, *research*, or a *learning*? If no, drop it.
2. Does this section restate what the code does? If yes, drop it.
3. Is this section a "how to use X" guide? If yes, move it to a README near X.
4. Are there TODOs or "we should later …" notes? If yes, tell the user to move them to Obsidian.
5. Is the H1 title concrete (not generic, no filler words)?
6. Is the date present as an italic line directly under the H1?
7. Is the filename `N-Topic.md` with the next sequential N?

If any answer fails the test, fix before saving.

## After writing the design doc

Go through the code and add comments mentioning this design doc in all the relevant places (just give the name of the document, inside backticks: e.g. `29-Snapshot Test Infrastructure.md`) (DON'T mention design docs in code in src-external folder)