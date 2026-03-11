---
description: Recap the session, memorize good practices, and generate documentation and design decision notes
---

This is the end of this session, let's recap and memorize things.

IMPORTANT: Before writing the design decision document, check if the conversation was compacted (look for a summary message mentioning compaction or a transcript file path). If so, read the full transcript JSONL file (path is in the summary message) using Read and Grep tools (NOT Python/Bash — the file is plain text, one JSON object per line). Use Grep to search for key discussion topics, alternatives, and our quotes (`"role":"user"` and `"role":"assistant"` lines). Read with offset/limit for context around matches. Compaction loses details that are critical for accurate design docs.

- Take a look at the code review and all the good practices we mentioned in the discussion, and memorize the important guidelines that T taught you, if any (don't bloat your memory). Put them most of the time in CLAUDE.md, and in MEMORY.md if it's something specific to me (e.g. never editing wip.md)
- Make a design decision document to remember the decisions we took and why we took them. (But only for important decisions, the small details can be left out, we want this document to be as concise as possible):
  - List all the alternatives we considered, their pros and cons, and why we did not choose them. List the pros and cons of the alternative we chose, and why we chose it. Don't be verbose or bullshit, only list the pros and cons that actually truly matter, and if there are none it's okay to not write anything. I want a complete list of all the things we discussed and agreed upon. Don't invent new things after the fact. Also keep quotes of the things I have said on those topics (but only in the rare cases when it was a long thought, and only when it adds something compared to what you already wrote).
  - List the notes that we took for later, the things we want to improve, the future expansions of the code, the things we considered and planned but did not implement yet
  - Dont add a `## Changes Made` section that would list the specific details, we only care about the high-level decisions
- Update the developer documentation with the new architecture of the code and all the changes we made, as well as the new things you have learned about the codebase. Avoid putting code extracts in the documentation, especially type declarations, as we don't want to have to keep them in sync between the code and the documentation. Instead, just mention the type name.
- In the code, add comments in all the relevant places to link to the design decision document (just give the name of the document, inside backticks: e.g. `2026-03-11 1-ISF Non-Regression Test Infrastructure.md`)
- Rename this conversation with `/rename` to a short, meaningful summary of what we worked on (e.g. "ping-pong-texture-fix", "compiler-bind-group-refactor"). Keep it under ~40 chars, lowercase with dashes.