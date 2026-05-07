---
description: Recap the session, memorize good practices, and generate documentation and design decision notes
---

This is the end of this session, let's recap and memorize things.

IMPORTANT: Before writing the design decision document, check if the conversation was compacted (look for a summary message mentioning compaction or a transcript file path). If so, read the full transcript JSONL file (path is in the summary message) using Read and Grep tools (NOT Python/Bash — the file is plain text, one JSON object per line). Use Grep to search for key discussion topics, alternatives, and our quotes (`"role":"user"` and `"role":"assistant"` lines). Read with offset/limit for context around matches. Compaction loses details that are critical for accurate design docs.

- Take a look at the code review and all the good practices we mentioned in the discussion, and memorize the important guidelines that T taught you, if any (don't bloat your memory). Put them most of the time in CLAUDE.md, and in MEMORY.md if it's something specific to me (e.g. never editing wip.md)

- Update the developer documentation with the new architecture of the code and all the changes we made, as well as the new things you have learned about the codebase. Avoid putting code extracts in the documentation, especially type declarations, as we don't want to have to keep them in sync between the code and the documentation. Instead, just mention the type name.
