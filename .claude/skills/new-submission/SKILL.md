---
description: Start a new call-for-projects / residency submission by cloning the Communale-2026 template.
disable-model-invocation: true
---

## What to do

1. Ask the user for:
   - **Target name** - used as the new folder name. Recommend lowercase kebab-case (e.g. `lille-vj-fest`, `sat-dome-2027`).
   - **Brief context**: venue (size, equipment), deadline, what they want to pitch, language of the submission.

2. Copy `communication/deliverables/1-communale-2026-application/` to `communication/deliverables/<n>-<target-name>/`, where `<n>` is the next free number (deliverables are numbered chronologically so the latest is easy to find). Exclude `node_modules/` (reinstall fresh) and `coollab-360.pdf` (old export). Then rename the template's `coollab-360.html` to `<target-name>.html` and update the `HTML_PATH` / `PDF_PATH` constants at the top of `export-pdf.js` to match - the Communale-specific name shouldn't carry into a new submission.

3. Run `npm install` in the new folder to refetch `puppeteer-core`.

4. Start browser-sync in the background:
   ```
   npx browser-sync start --server "<new-folder>" --files "<new-folder>/**/*" --startPath <target-name>.html
   ```
   Report the localhost URL.

5. Tell the user we're ready. Suggest first edits: subject + recipient in `MAIL.txt`, the kicker/title/lede on the cover.

## If you modify the PDF export

`export-pdf.js` (headless Brave via `puppeteer-core`) has load-bearing ordering: set viewport -> emulate print media -> measure -> `page.pdf()`. Inline comments explain why - read them before touching anything. The single-tall-page approach (explicit `width`/`height` in `page.pdf()`) was chosen after `@page { size: auto }` made Chrome paginate unexpectedly.

## Image gotchas

- **Phone / DSLR images are huge** (5000+ px wide, 10+ MB). Always resize before adding to `images/`. Target max 1800 px wide, JPEG quality ~85. Pick whatever tool is convenient on the host OS.
- **Truncated downloads silently corrupt JPEGs**. If you backgrounded a download and killed the task, the file may be partial. Re-download in foreground or check with `file <path>` (HTML response = wrong file).

## Image A/B comparison pattern

When the user gives a new image to test against an existing one:
1. Rename current `<image>.jpg` -> `<image>-1.jpg`
2. Download / process the new one as `<image>-2.jpg`
3. Stack two `<figure class="volet-figure">` blocks with `<div class="variant-label">OPTION X - description</div>` between them
4. Add the `.variant-label` CSS rule temporarily
5. After the user picks, rename the chosen file back to `<image>.jpg`, delete the other, remove the label CSS

## Editorial conventions - match Coollab brand

- **Three brand colors**: peach `#F4AD7F`, purple `#8656D7`, blue `#30A7F5`. When the structure allows, give each major section its own color from this palette (the Communale template uses one per volet, but the structure isn't fixed - adapt to whatever the new submission's outline looks like).
- **Coollab signature gradient**: `linear-gradient(135deg, #f4ad7f 0%, #8656d7 50%, #30a7f5 100%)`. Used on h2 separator lines, every other one reversed for rhythm.
- **Dark theme**: html / body `#0E0E14`, sheet `#1B1B24`. Slate dark with violet box-shadow.
- **Typography**: Inter (body), Space Grotesk (display/titles).
- **Accent color** for non-volet UI (kicker, links, bullets, contact): soft lavender `#E8E3F2` (near-white with a violet tint).

## How to iterate with the user

- The user iterates fast. Apply small changes immediately, the browser hot-reloads, move on. Don't ask permission for each tweak.
- When the user asks "is X clearer than Y?" - give a direct opinion + reasoning + the suggested wording. They review everything live in the browser.
- Cut redundancies - info already in titles, links, or section headers should not be repeated in body copy.
- The user values brevity and honesty. Push back on weak phrasings ("Elles bénéficient aussi à Communale" felt like marketing fluff and got softened to a conditional "Et si d'autres artistes utilisent Coollab à l'avenir...").

## When to export the PDF

**Once, at the very end** - only when the user signals they're done iterating, or when they explicitly ask for an export. The browser preview is the source of truth during iteration; the PDF is the final deliverable. Don't offer to re-export between tweaks.

Export command: `cd <folder> && node export-pdf.js`.

## Mail companion

`MAIL.txt` is the email body the user sends with the PDF attached. Keep it short (pitch in 3-4 lines + reference to the attached PDF). Subject line format follows the call's instructions - for Communale: `Appel à projet - Le Club - <project-name>`.
