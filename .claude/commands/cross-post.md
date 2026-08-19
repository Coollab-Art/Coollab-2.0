---
description: Turn a piece of news (usually a new blog post) into a ready-to-paste post pack for every platform.
---

Generate one tailored draft per platform from a single piece of news. **Drafts only - this publishes nothing** (no automation yet; see `communication/AUTOMATION.md`). All copy, taglines, hashtags, and CTAs come from `communication/brand/wording.md` and `links.md` - reuse them verbatim, don't invent new phrasings.

## What to do

1. **Gather the inputs:**
   - **The news** - a blog post (`website/blog/*.md`) or a short description.
   - **The canonical link** to point to (usually the blog URL).
   - **The asset(s)** to attach (from `communication/brand/assets/` or a deliverable). If none exists, say what's needed and ask - don't invent.
   - **Which platforms** (default: Mastodon, Bluesky, Twitter, Instagram, LinkedIn, Discord, Patreon).
     **Don't include YouTube** - that channel is for videos; only add it on the rare occasion the news is itself
     video-shaped. Steam / Product Hunt are launch moments only, and neither page exists yet.
   - **Instagram: a feed post OR a Story, never both.** Which one depends on the news:
     - **Feed post** when it's something to look at - a new feature, a visual result - and we have images that
       earn a permanent slot in the grid.
     - **Story** when it's the more technical kind of news that Instagram's audience cares less about, or when
       there's no image worth putting in the feed. It reaches the people who follow us without cluttering the
       grid, and it disappears.
     The feed is our portfolio; a dev-detail post sitting in it permanently costs more than it gains.
     - **Big announcements are the exception: do both.** But the Story must *add* something, never restate the
       post - most of the people seeing it already saw the post. Thanking people for the response, a
       behind-the-scenes note, or a peek at what's next all work. Save it to a Highlight so it stays reachable.
       (Pinning isn't a reason to make a Story - a feed post can be pinned to the grid directly.)

2. **Always build the image cards.** Every cross-post gets a set of 1080x1080 cards: a cover slide (kicker, big
   gradient title, tagline, one chip per pillar) plus one card per pillar (number, title, ~3 bullets,
   illustration). Copy `cards.html` + `cards.css` from `2-Coollab-2-0-Announcement/` as the starting point and
   rewrite the content. Rules:
   - **No catch phrase / tagline under the title.** A card is read in about a second, and title + ~3 bullets is
     already the whole message; a subtitle becomes a fourth text layer that competes with it and almost always just
     restates the title ("New rendering engine" / *"A reworked engine, opening the door to new effects"*). **If a
     title feels too vague to stand on its own, fix the title - don't patch it with a subtitle.** (The cover card
     is the exception: there the tagline *is* the message.)
   - **Keep the cards platform-neutral.** No "Swipe ->", no "link in bio" - the same cards get posted to Mastodon,
     Bluesky and Twitter, where 4 images render as a *grid*, not a swipeable carousel. The numbered pillar chips on
     the cover already tell the viewer there is more than one slide.
   - **Nothing may overflow** - the cards are fixed 1080x1080 with `overflow: hidden`, so text that doesn't fit is
     silently cut. Check every card in the browser before exporting.
   - **Body text must be >= ~36px, and never shrink it to stop a line wrapping.** A 1080px card is displayed about
     390pt wide in a phone feed, so multiply by ~0.36 to get the real size: 30px is a ~11pt whisper, 42px is a
     comfortable ~15pt (iOS body text is 17pt). A bullet wrapping onto a second line is cosmetic; unreadable text
     is a real failure. Keep bullets to 1-2 lines by **shortening the words**, not the type.
   - **Colour must be accessible and never carry meaning on its own.** Read the "Color contrast and inclusive
     color" section of `website/README.md` - the same rules apply here. In short: the brand purple fails AA as
     text (3.5:1 on the dark card, vs peach 9.1 and blue 6.5), so text takes the lightened variant while borders
     and stripes keep the true brand colour; and every colour-coded pillar also carries its `01/02/03` number, so
     the purple/blue convergence under colour blindness costs nothing. Compute contrast, don't eyeball it, and
     scale card px by ~0.36 first to get the size a phone actually shows.
   - **Show illustrations uncropped.** Don't force them into a fixed square with `object-fit: cover` - our
     illustrations are not all the same shape. Cap the width and let the height follow the aspect ratio.
   - **Use images that already have the color overlay baked in** (e.g. `website/static/img/blog/<slug>/*.jpg`,
     produced by `bake_overlay.py`), not the raw source art.
   - **Footer is just `coollab-art.com`** - no product name, no other chrome.
   - **Export with the shared script**, don't screenshot by hand. Give each `.card-square` a `data-name`
     (`01-cover`, `02-vjing`, ...), then from the repo root:
     `node communication/deliverables/export-cards.js <n>-<slug>`
     It writes 1080x1080 PNGs into the deliverable's `cards/` and **exits non-zero if any card is clipped**.
     (One-time setup: `npm install` in `communication/deliverables/`.)

3. **Create the pack** under `communication/deliverables/<n>-<slug>/`, where `<n>` is the next free number
   (deliverables are numbered chronologically so the latest is easy to find - check the folder first):
   - **`POST.md` - one file that is the whole post** (capitalised so it stands out from the per-platform files).
     This is the short version, used as-is by the feed platforms (see "Two texts, not one per platform" in
     `brand/voice.md`). Sections:
     - `## Platforms` - a **checkbox list of every platform to post on**. `POST.md` exists to make posting fast,
       so **be terse**: a platform that takes the post as-is gets nothing but its name. Only platforms needing a
       change get a note, and that note says just what to change (a different handle, an inserted clause, a link
       moved to the first comment, "`post-long.md`"). No character counts, no explanations of why - the
       constraints table below is where that lives.
     - `## Content` - the text itself, as plain paragraphs.
     - `## Images` - just where they are ("The `cards` folder."). Not the export command, not the filenames.
     - `## Alt text` - the alt texts as plain paragraphs, in card order, nothing else.

     **Nothing in `POST.md` but what gets pasted.** No code fences, no tables, no labels, no commentary, no
     restating what the order or the folder obviously is - every extra word slows down the person posting.
   - **`post-long.md`** - the same pitch plus the ~3 feature bullets, for the text-first platforms (Discord,
     LinkedIn, Patreon). See "Two texts, not one per platform" in `brand/voice.md`. Skip this file only if the
     news has nothing worth bulleting.
   - **Any other file only when a platform's whole body genuinely differs** - e.g. `instagram-story.md` (a Story
     is a different format). Markdown, named after the platform, and **just the text** - at most one line at the
     top for a format note. The reason it deviates is already in the `## Platforms` checklist; don't repeat it.
     A one-line tweak needs no file at all.
   - **Don't include a posting order, a "don't change the slug" warning, or notes about which platforms lack an
     API.** That's all either obvious or lives in `AUTOMATION.md`.

4. **Report** the folder path, and verify the text fits the tightest limits below by counting - don't estimate.

## Platform constraints

Reference for writing the `## Platforms` notes - don't paste this table into a deliverable.

| Platform | Limit | Images | Quirks |
| --- | --- | --- | --- |
| Mastodon | 500 chars | 4 max | Link inline, no penalty. Capitalize multi-word hashtags if any are used. |
| Bluesky | 300 chars (link included) | 4 max | Images and a link-preview card are mutually exclusive - pick one. |
| Twitter/X | 280 chars (any link counts as 23) | 4, shown 2x2 | Attaching images suppresses the link preview. Thread only if unavoidable. |
| Instagram feed | 2200 chars | 20 (carousel) | Links **not** clickable - write the URL anyway. 1:1 or 4:5. |
| Instagram Story | very short | 1 per slide | 9:16. The link goes in a clickable link sticker. Gone after 24h unless saved to a Highlight. |
| LinkedIn | ~3000 chars | multi-image, or a PDF "document" carousel | Takes `post-long.md`, but **renders no markdown** - strip `##` and `**`. External links cost reach - repeat the link in the first comment. |
| YouTube | short | **1** image | Community tab only; not a cross-post target (see step 1). |
| Discord | - | any | Takes `post-long.md` as-is; markdown renders and a pasted link auto-embeds. |
| Patreon | - | inline | Takes `post-long.md`, with the title in Patreon's own title field. No backers-only extra content. No posting API. |
| Steam / Product Hunt | - | - | Launch moments only, and neither page exists yet. See `AUTOMATION.md`. |

## Notes

- **Don't fabricate** assets - if a teaser image/video doesn't exist, ask.
- **Dev news -> blog first**, then cross-post (see `communication/blog-posts.md`).
- **Summarize the post yourself** - posts carry no TLDR; read the whole post and write each platform's summary from it.
