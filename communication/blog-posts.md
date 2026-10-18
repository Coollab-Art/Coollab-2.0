# Writing a blog post

The blog is the primary channel for dev news and announcements; everything else (socials, Discord) cross-posts *from* it via `/cross-post`.

It carries important news only: major versions and in-depth looks at what we are building. A regular version gets social posts from its release notes instead (`/release` lists them), so the blog isn't flooded with every alpha.

## Voice & structure

- Voice, taglines, and the standard call-to-action live in `brand/voice.md` and `brand/wording.md` - follow them, don't reinvent phrasings here.
- Open with a short hook, then the body in titled sections (one idea each), then a closing CTA. The 2.0 announcement (`website/blog/2026-07-26-coollab-2-0.md`) is the reference for the `<TextBlock>` image+text rhythm.

## Mechanics (Docusaurus)

- **Frontmatter**: `title`, `slug`, `description`, `authors`, `tags`, `image`. See an existing post for the exact shape; authors are defined in `website/blog/authors.yml`.
- **Always set a `slug`.** Without it Docusaurus derives a date-based URL (`/blog/2026/07/26/coollab-2-0`); a `slug: coollab-2-0` gives the shareable `/blog/coollab-2-0`. Pick it once and don't change it afterwards - the URL goes out in every cross-post.
- **`description`** is the one-liner shown on the blog *card* (the grid on `/blog`) and as the SEO/share preview. Keep it to a single line. The card deliberately shows only the title, image, and this line.
- **No `<!-- truncate -->` marker.** We don't split posts into an excerpt + rest.
- **Cover image and social preview**: `image: /img/blog/<slug>/<name>`

## After publishing

Run `/cross-post` on the new post to generate the per-platform pack. It writes the summary for each platform from the post's content.
