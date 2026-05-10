---
description: Recap the session, dispatch every finding to its right destination via the specialized commands, and update direct-edit docs
---

## 1. Compaction check

If the conversation was compacted (look for a summary message mentioning compaction or a transcript file path), read the full transcript JSONL file using Read and Grep tools (NOT Python/Bash - the file is plain text, one JSON object per line). Without the original transcript, classification and post-mortem writing will miss critical detail.

## 2. Code review

- Invoke the `/code-review` skill on the work done this session.
- Then prompt the user to do their own pass before continuing.

## 3. Walk the session and classify findings

Go through what actually happened - code changes, discussions, surprises, decisions made, rules agreed on, ideas raised. For each finding, decide which bucket it belongs in using this dispatch table.

**Mental model:** Obsidian = the future, post-mortems = the past. Alternatives considered for work that has *shipped* go in a post-mortem. Alternatives considered for work that's still pending - even if leaning toward a choice - go in Obsidian until the work lands.

| Finding                                                                                          | Destination                                             | How                                                  |
| ------------------------------------------------------------------------------------------------ | ------------------------------------------------------- | ---------------------------------------------------- |
| Hard decision **on shipped work** (alternatives considered, rejected, chosen, implemented)       | `Post-Mortems/`                                         | Run `/post-mortem`                                   |
| TODO or HACK tied to a specific line or block of code                                            | The source file itself                                  | Add a `// TODO` or `// HACK` comment inline        |
| Forward-looking idea, TODO, plan, research note, alternatives still being weighed, open question (not tied to one specific spot in the code) | `Obsidian-Vault/Coollab/`                               | Run `/obsidian-note`                                 |
| Implemented work that's now done (referenced as a TODO in the vault, or as a `// TODO`/`// HACK` comment in code) | Vault items + in-code comments                          | Run `/todos-cleanup`                                 |
| Coding rule we want to follow, OR surprising library behavior / hidden invariant                 | Project `CLAUDE.md` (right subsection, or `## Gotchas`) | Run `/learnings`                                     |
| Architecture / code-structure documentation                                                      | `docs/Dev/Code Structure/`                              | Run `/dev-doc`                                       |
| Personal quirk specific to this user (e.g. "never edit `wip.md`")                                | `memory/MEMORY.md`                                      | Apply the auto-memory rules from the system prompt   |

A single session typically produces multiple findings across several buckets. Don't try to batch them - invoke each specialized command per finding (or per cluster of related findings going to the same destination), so each gets the attention its rules require.

## 4. Order

Run things in this order:

1. Compaction check (above).
2. Code review (above).
3. Dispatch findings to specialized commands. Suggested order: post-mortems first (they reference the most context, easier while still fresh), then learnings, then dev docs, then obsidian-note, then todos-cleanup last (cleanup needs to know what landed).
4. Direct edits last: anything that goes through the auto-memory system (`memory/MEMORY.md`), and any direct edits the specialized commands aren't responsible for.

## 5. Tone

Be terse. The orchestrator's job is to *route*, not to write. When dispatching, pass the relevant context to the specialized command - don't restate its rules here.
