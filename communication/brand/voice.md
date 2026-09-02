# Coollab - voice

Worked example: the 2.0 announcement pack, `deliverables/2-Coollab-2-0-Announcement/` (`POST.md` and `POST-LONG.md`).

## Rules

- **"We" for the project, "I" for the personal.** Announcements, features, anything Coollab-the-project says is "we", even when one person did the work. But a thank-you, a behind-the-scenes note, or anything about how the work *feels* is first person - "this truly motivates me to keep going" is warmer and truer than "us", and it's where the human behind Coollab should be visible. Typically Stories and Discord.
- **Enthusiastic, no hedging.** No "to be clear...", no caveats about what won't ship, no self-deprecation, no pre-emptive expectation management. The nuance belongs in the blog article; the post is there to excite. Exclamation marks are welcome.
- **Short.** A hook sentence and the link. Resist adding paragraphs of context or explanation - if it needs explaining, that's what the article is for, and the cards have already carried the detail.
- **Feature lists are lists of names, not explanations.** `3D renderer, Text, Fluid Simulation, Feedback, Gaussian Splats, and much more!` - capitalized feature names, comma-separated, closing on "and much more!". Don't expand each one into a sentence.
- **Superlatives are fine**: "tons of exciting new features", "much more".
- **Comparisons are compact and do the work of a paragraph**: "Resolume-like VJing UI", "beginner-friendly alternative to TouchDesigner".
- **No meta-commentary about posting** - "I finally wrote it all down", "for those who follow along here", "the short version is". Just say the thing. A plain announcement is not meta-commentary and is welcome where we are talking to people directly: "*New blog post is out!*" opens the Discord version.
- **Emoji: one per line when the post is a short marker list, a couple placed for punch when it is prose.** In a marker list each line opens with one and the emoji *is* the bullet - 🔥 for the pitch, 📌 for the link, 🗓️ for the timing. In prose keep them rare: 🥳 next to the title, 🔥 after the promise, and never one per item of a feature list. Always write the **actual emoji character**, never the `:fire:` shortcode - even for Discord, which renders both.
- **A loose timing line is welcome; a date is not.** "Releasing later this year!" answers the one question the cards cannot and carries nothing to miss. Anything sharper - a month, a window, a version number - stays in the article, where it can be corrected after the fact; point at the link and let it carry the detail ("More details, and the release schedule, in the dedicated article!").
- **Links get an inviting label that promises something specific**, not a bare URL and not "Read the full post".

## Two texts, not one per platform

There are exactly **two** versions of any post, and every platform takes one of them unchanged:

- **Short** (`POST.md`) - the pitch, the link, the credit. For the feed platforms, where the cards carry the detail: Mastodon, Bluesky, Twitter, Instagram.
- **Long** (`POST-LONG.md`) - the same pitch, with a title line and a casual direct-address opener, for Discord, LinkedIn and Patreon. Longer only in the sense that it has room to greet people; **not** an excuse to restate the cards. The ISF pack is the model - a heading, "*New blog post is out!*", the same one-line pitch as the short version, the link. If a post genuinely has nothing to add over the short text, skip this file.

Don't re-tailor beyond that - only adapt when a hard constraint forces it (a character limit, a handle that doesn't exist there, a platform that can't render markdown). A cross-post pack should look repetitive; that's correct.

- **The text must add something the cards don't.** The cards carry the feature list, so a text that summarises the same features is wasted space - the reader has already seen it. Spend those characters on what the images can't say: what the thing *is* for someone who has never heard of it, and when they can have it. The ISF pack is the model:

  ```
  🔥 ISF is a format that allows anyone to create cool shader effects and share them. And you will be able to import them in Coollab 2.0!
  📌 More details, with videos: https://coollab-art.com/blog/isf
  🗓️ Releasing later this year!
  ```
- **No headline line when the cards carry it.** Don't repeat "Coollab 2.0 🥳" in the text if the cover card already says it - open straight on the pitch.
- **No hashtags.** We don't use them, even on Instagram. (The sets in `wording.md` are there if we ever change our minds.)
- **The link is introduced with a colon and never stands bare**: `📌 More details, with videos: <url>` on its own marker line, or `... in the dedicated article: <url>` inline in prose. What the rule forbids is a contentless "read more!" line - the label has to promise the specific thing behind the link.
- **Credit line is plain**, at the end, no emoji: `Illustrations by 1m1`. Use the `@handle` form only on the platform that handle belongs to - elsewhere it fails to resolve or, worse, tags a stranger.
- **Markdown is not universal.** Discord and Patreon render it; **LinkedIn renders none**, so `##` and `**` would show up as literal characters there - strip them. Instagram captions have no formatting at all.