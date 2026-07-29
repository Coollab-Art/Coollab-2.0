# Coollab - voice

Worked example: the 2.0 announcement pack, `deliverables/2-Coollab-2-0-Announcement/` (`POST.md` and `post-long.md`).

## Rules

- **"We" for the project, "I" for the personal.** Announcements, features, anything Coollab-the-project says is "we", even when one person did the work. But a thank-you, a behind-the-scenes note, or anything about how the work *feels* is first person - "this truly motivates me to keep going" is warmer and truer than "us", and it's where the human behind Coollab should be visible. Typically Stories and Discord.
- **Enthusiastic, no hedging.** No "to be clear...", no caveats about what won't ship, no self-deprecation, no pre-emptive expectation management. The nuance belongs in the blog article; the post is there to excite. Exclamation marks are welcome.
- **Short.** A hook sentence, ~3 bullets, the link. Resist adding paragraphs of context or explanation - if it needs explaining, that's what the article is for.
- **Feature lists are lists of names, not explanations.** `3D renderer, Text, Fluid Simulation, Feedback, Gaussian Splats, and much more!` - capitalized feature names, comma-separated, closing on "and much more!". Don't expand each one into a sentence.
- **Superlatives are fine**: "tons of exciting new features", "much more".
- **Comparisons are compact and do the work of a paragraph**: "Resolume-like VJing UI", "beginner-friendly alternative to TouchDesigner".
- **No meta-commentary about posting.** Don't write "I finally wrote it all down", "for those who follow along here", "the short version is". Just say the thing.
- **Emoji: a couple, placed for punch.** 🥳 next to the title, 🔥 after the promise. Not one per bullet. Always write the **actual emoji character**, never the `:fire:` shortcode - even for Discord, which renders both.
- **Dates and schedules stay in the article.** Never put a release window in a social post - point at the article and let the link promise it ("More details, and the release schedule, in the dedicated article!").
- **Links get an inviting label that promises something specific**, not a bare URL and not "Read the full post". On platforms without link markup, put the sentence on the line above the URL.

## Two texts, not one per platform

There are exactly **two** versions of any post, and every platform takes one of them unchanged:

- **Short** (`POST.md`) - the pitch, the link, the credit. For the feed platforms, where the cards carry the detail: Mastodon, Bluesky, Twitter, Instagram.
- **Long** (`post-long.md`) - the same pitch plus the ~3 feature bullets. For the text-first platforms, which have no character pressure and an audience that came to read: Discord, LinkedIn, Patreon.

Don't re-tailor beyond that - only adapt when a hard constraint forces it (a character limit, a handle that doesn't exist there, a platform that can't render markdown). A cross-post pack should look repetitive; that's correct.

- **No headline line when the cards carry it.** Don't repeat "Coollab 2.0 🥳" in the text if the cover card already says it - open straight on the pitch.
- **No hashtags.** We don't use them, even on Instagram. (The sets in `wording.md` are there if we ever change our minds.)
- **The link goes inline, introduced with a colon**: `More details, and the release schedule, in the dedicated article: <url>`. Not a separate "read more!" line.
- **Credit line is plain**, at the end, no emoji: `Illustrations by 1m1`. Use the `@handle` form only on the platform that handle belongs to - elsewhere it fails to resolve or, worse, tags a stranger.
- **Markdown is not universal.** Discord and Patreon render it; **LinkedIn renders none**, so `##` and `**` would show up as literal characters there - strip them. Instagram captions have no formatting at all.