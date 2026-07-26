---
description: Turn a piece of news (usually a new blog post) into a ready-to-paste post pack for every platform.
---

Generate one tailored draft per platform from a single piece of news. **Drafts only - this publishes nothing** (no automation yet; see `communication/AUTOMATION.md`). All copy, taglines, hashtags, and CTAs come from `communication/brand/wording.md` and `links.md` - reuse them verbatim, don't invent new phrasings.

## What to do

1. **Gather the inputs:**
   - **The news** - a blog post (`website/blog/*.md`) or a short description.
   - **The canonical link** to point to (usually the blog URL).
   - **The asset(s)** to attach (from `communication/brand/assets/` or a deliverable). If none exists, say what's needed and ask - don't invent.
   - **Which platforms** (default: Mastodon, Bluesky, Twitter, Instagram, LinkedIn, Discord; add YouTube / Patreon when relevant; Steam / Product Hunt for launches).

2. **Create the pack** under `communication/deliverables/<slug>/` (kebab-case) - one file per platform. Make each **self-contained**: which asset to attach, the image alt-text to add, and any ordering dependency (e.g. "post after the blog is live"). Pull hashtags and the call-to-action from `wording.md`.

3. **Report** the folder path and the recommended posting order.

## Per-platform format

- **`mastodon.txt`** - <=500 chars. Link inline is fine (no penalty).
- **`bluesky.txt`** - <=300 chars (the link counts toward it); it renders as a preview card.
- **`twitter.txt`** - <=280 chars; link renders as a preview card. If it needs more room, write a numbered thread (one block per tweet).
- **Instagram** - for a small announcement (e.g. a new blog post), a **Story alone** is usually best:
  - **`instagram-story.txt`** - short 9:16 Story text; add a **link sticker** (clickable) to the target URL.
  - **`instagram-post.txt`** (feed post, bigger news only) - caption up to 2200 chars; **links aren't clickable**, so write the URL as plain text (don't touch the bio link). Note the aspect (4:5 or 1:1).
- **`linkedin.txt`** - professional but warm; up to ~3000 chars. External links get less reach - put the link in a first comment (write it at the bottom of the file).
- **`youtube-community.txt`** - short text + image, or a pointer to the video. Only when there's something visual to anchor it.
- **`discord.txt`** - casual, markdown OK; more behind-the-scenes. A pasted link auto-embeds.
- **`patreon.md`** - long-form markdown, the richest version (deep dev news, backer detail).
- **`steam.txt`** - launches / betas / big updates only. Title + body, Steam BBCode, wishlist CTA.
- **`product-hunt.txt`** - big-moment launches only. Tagline, description, first maker comment, gallery images.

## Notes

- **Don't fabricate** assets - if a teaser image/video doesn't exist, ask.
- **Dev news -> blog first**, then cross-post (see `communication/blog-posts.md`).
- **Summarize the post yourself** - posts carry no TLDR; read the whole post and write each platform's summary from it.
