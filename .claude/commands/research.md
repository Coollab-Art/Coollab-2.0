---
description: Survey all ideas, TODOs, plans, research notes, and in-code TODO/HACK comments related to a given topic. Read-only.
---

## What to search

**Obsidian vault** (`Obsidian-Vault/Coollab/`):
- The dedicated file for the topic if one exists (e.g. `Audio.md` for the Audio topic).
- Bullets in other files that reference `[[Topic]]` via wikilinks.
- Bullets/sections that mention the topic by name, including synonyms and related terms.

**Code TODOs and HACKs** (the source tree, excluding `src-external/`):
- Topic-tagged comments: `// TODO(Audio)`, `// HACK(Audio)`.
- Comments that mention the topic by name without the tag.
- TODOs/HACKs in source files that clearly belong to the topic (e.g. anything in `runtime/src/audio_capture.rs` for Audio).

Cast a wide net - false positives are easy to skim past, but missing items defeats the survey.

## Output format

Just give the content. Don't include file paths, line numbers, or which surface (Obsidian vs code) the item came from - the user wants the ideas, not the metadata.

Group items by significance:
- **Big ideas, open design questions, planned features, research that needs a decision** at the top.
- **Concrete TODOs** in the middle.
- **Small fixes (renames, perf tweaks, polish, minor cleanups)** at the bottom - they're noise during topic exploration and shouldn't drown out the larger ideas.

Each item: a short one-line description.

## Surface, don't drop

The user is gathering context, not asking for a plan. Surface everything you find - don't drop items as "not important enough". Demoting them to the small-fixes section is fine, but every item should appear somewhere.
