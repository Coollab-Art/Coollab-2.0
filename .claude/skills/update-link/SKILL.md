---
description: List (and update) every place a Coollab link / social account lives when adding, changing, or removing one.
---

Coollab's links live in a few canonical spots plus the external profiles themselves. Run this whenever a link or social account is added, changed, or removed, so none of them drift out of sync.

## What to do

1. **Get the specifics:** which platform, whether it's an **add / change / remove**, and the old and/or new URL + handle.

2. **Find every existing occurrence (change / remove).** Grep the repo for the old URL, the handle, and the bare domain, and report each file + line so nothing is missed - e.g. `mastodon.social/@Coollab`, `@coollab_art`, `coollab-art.com`. Update or delete each hit.

3. **Update the canonical sources:**
   - `communication/brand/links.md` - the doc source of truth (the table row).
   - `website/src/links.js` - the website source of truth. Editing the URL here propagates to the footer, navbar, and homepage automatically.
   - `src/apps/editor/src/feedback/links.rs` - the links the editor itself shows (About, the feedback dialog, the report fallback): the website, Discord, GitHub, the email, the privacy page.
   - `communication/brand/wording.md` - only if the link appears in a bio or CTA (the standard social bio's `🔗` line, the Discord / website CTAs).

4. **Adding or removing a *platform* also needs its icon wired into the website:**
   - `website/src/theme/Footer/index.js` - add/remove the entry in the `SOCIAL_ICONS` map (react-icons; use `react-icons/fa6` for newer glyphs like `FaBluesky`, `FaXTwitter`, `FaTiktok`).
   - `website/docusaurus.config.js` - add/remove the `<a>` + inline SVG in the navbar `navbar-socials` block.
   - `website/src/components/SocialsBigButtons.js` - only if it belongs in the homepage "follow us" curated set.
   - `communication/AUTOMATION.md` - add/remove its row in the automatability matrix.

5. **Rebuild the website** to confirm nothing broke: `cd website && npm run build`.

6. **Remind the user of the external places grep can't reach:**
   - Set / update / remove the link on the platform's **own profile** (bio, or the dedicated website field).
   - **Cross-link:** if other profiles link to this account, update those too (usually only the website is linked everywhere).
