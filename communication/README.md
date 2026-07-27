# communication/

## brand/

The single source of truth for how we describe Coollab - wording, taglines, links, hashtags, bios, assets. Read it before writing copy.

## blog-posts.md

How to write a website blog post - content conventions (voice, structure) and the Docusaurus mechanics. Read it before writing a post; the blog is what everything else cross-posts from.

## deliverables/

One subfolder per discrete piece of work (a submission, an announcement, a cross-post pack...).

**Folders are numbered in chronological order** - `1-communale-2026-application/`, `2-Coollab-2-0-Announcement/`, ... - so the most recent work is always the last one alphabetically. Give a new deliverable the next free number.

Two double as reusable templates: `1-communale-2026-application/` (submission / residency HTML + PDF) and `2-Coollab-2-0-Announcement/` (social cards + post pack).

## Workflows & automation

Slash-commands (in `.claude/commands/`): `/cross-post` (news -> per-platform post pack), `/new-submission` (clone a submission template), `/update-link` (sync a link change across every place it lives). Posting is manual for now - see `automation.md` for the tool comparison and the path to automate.
