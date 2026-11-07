---
description: After implementing something, find and hard-delete the markers that are now obsolete - both Obsidian items and in-code TODO/HACK comments.
---

IMPORTANT: First check if the conversation was compacted (look for a summary message mentioning compaction or a transcript file path). If so, read the full transcript JSONL file (path is in the summary message) using Read and Grep tools (NOT Python/Bash - the file is plain text, one JSON object per line). Use Grep to search for what was actually implemented this session, what features landed, what markers were referenced. Read with offset/limit for context around matches. Compaction loses the conversation context that drives cleanup decisions.

## Determine what was implemented

In order of preference:
1. **Explicit argument** from the user (e.g. "we just finished X" or a specific feature name) - best.
2. **Recent git log** - `git log --oneline` of recent commits on the current branch since it diverged from main, plus the working tree's staged/unstaged changes. Look for what new functionality landed, not just refactor noise.
3. **Conversation context** - what was the focus of this session?

If you can't confidently identify the implemented work from these signals, **ask the user** what to clean up rather than guessing.

## Search both surfaces

Cleanup runs against two surfaces. Search both:

**Obsidian vault** (`obsidian-vault/Coollab/`):
- Grep for notes, bullets, sections, or files that name the implemented thing.
- Cast a wide net: direct keyword matches (feature/function/struct names), `[[wikilinks]]` to feature pages (the page itself plus any bullet referencing it), synonyms and related terms.

**Code TODOs and HACKs** (the source tree, excluding `src-external/`):
- Grep for `// TODO` and `// HACK` comments that mention the implemented thing. TODOs usually have a topic tag like `TODO(Audio)` - when the implemented work matches a known topic, grep for that tag too.
- Comments next to or inside the code that just landed are the most likely candidates - look there first.

False positives are recoverable - git can undo any deletion. False negatives are worse: stale markers clutter planning context and the user may forget they're there. **Bias toward proposing deletion when in doubt.**

## Hard delete

Delete candidates without asking the user first.

**Vault items:**
- **History and settled decisions belong in post-mortems, not the vault.** Once a decision is settled (or the work ships), the note must be left containing only still-open content (or deleted entirely if nothing remains). Delete the rationale, alternatives-considered, answered open questions, and any "Progress" / "Reversal" / "Done" narration - that record lives in the post-mortem. The vault tracks what's still open; the post-mortem holds settled decisions and what happened.
  - **Before deleting a settled decision, grep `post-mortems/` and confirm it is actually recorded there.** This rule says where such content *belongs*, not that it already arrived - a design section can predate any post-mortem, or belong to work whose recap never wrote one. If it isn't there, run `/post-mortem` first and delete only once it is. Deleting on the assumption loses the alternatives-considered outright, which is the one thing nothing else in the repo records.
- Remove the bullet line. For nested children, evaluate each one individually - delete the implemented ones, keep any that are still open (and keep the parent, since it provides context).
- For whole sections (`## Heading`): remove the heading and the section's content together. Confirm the heading-level removal extra carefully - sections often contain bullets that aren't all done.
- For whole-file matches (the entire note describes one feature that's now done): before deleting, verify every bullet/section in the file is actually implemented - one open item is enough reason to keep the file. If safe to delete, leave `[[wikilinks]]` to it in other notes alone (they become unresolved, which is fine and preserves the historical context).

**Code comments:**
- Remove the `// TODO` or `// HACK` line(s). If the comment spans multiple lines, remove all of them.
- If the comment was inline (`code; // TODO ...`), keep the code, drop the comment.

## Bias toward deletion

- If an item is only **partially** implemented (parent feature done, sub-bullet describes a follow-up that's still open), propose deleting the done parts and ask whether the follow-up should stay, be edited, or be moved.
- If wording is ambiguous (could match either implemented or unimplemented work), surface the ambiguity but lean toward proposing deletion - git makes mistakes cheap to undo.
- Clean up the immediate area around each deletion - no double blank lines, no orphaned section headings whose only content was deleted. But don't reformat unrelated parts of the file.

## After cleanup

Tell the user what was deleted and from where (e.g. "Removed 4 bullets from `Roadmap Dev.md`, 2 TODO comments from `runtime/src/midi.rs`, no whole files deleted"). Flag any HACK comment deletions separately - HACKs can be workarounds for unrelated problems still present, so the user may want to give those extra attention in the git diff.
