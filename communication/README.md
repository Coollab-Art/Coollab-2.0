# communication/

## brand/

The single source of truth for how we describe Coollab - wording, taglines, links, hashtags, bios, assets. Read it before writing copy.

## blog-posts.md

How to write a website blog post - content conventions (voice, structure) and the Docusaurus mechanics. Read it before writing a post; the blog is what everything else cross-posts from.

## deliverables/

One subfolder per discrete piece of work (a submission, an announcement, a cross-post pack...).

**Anything in a deliverable that a human reads or pastes is named in CAPS** - `POST.md`, `POST-LONG.md`, `INSTAGRAM-STORY.md`, `MAIL.txt`, `OUTLINE.md`. Everything else stays lowercase: the machinery that produces those (`cards.html`, `cards.css`, `bake_overlay.py`, `export-pdf.js`) and the folders it writes to (`images/`, `cards/`). So opening a deliverable, the files to act on are the ones shouting.

**Folders are numbered in chronological order** - `1-communale-2026-application/`, `2-Coollab-2-0-Announcement/`, ... - so the most recent work is always the last one alphabetically. Give a new deliverable the next free number.

Two double as reusable templates: `1-communale-2026-application/` (submission / residency HTML + PDF) and `4-isf-effects/` (social cards + post pack - copy its `cards.html` / `cards.css`, which carry the current cover treatment).

## Workflows & automation

Slash-commands (in `.claude/commands/`): `/cross-post` (news -> per-platform post pack), `/new-submission` (clone a submission template), `/update-link` (sync a link change across every place it lives). Posting is manual for now - see `AUTOMATION.md` for the tool comparison and the path to automate.
