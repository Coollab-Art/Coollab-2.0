# communication/

Announcements, open-call submissions, press kits, and the shared brand assets / wording behind them.

## deliverables/

Each subfolder is one discrete piece of communication work — a residency / call-for-projects submission, a public announcement, a press kit, etc. `node_modules/` inside them is gitignored (reinstalled fresh per folder).

Two subfolders double as reusable references:

- **`communale-2026-application/`** — a working submission template: HTML + CSS + a `puppeteer-core` PDF export script. The starting point for a new call-for-projects / residency submission.
- **`Coollab-2-0-Announcement/`** — an example of the lighter HTML-cards layout, for announcements that ship in multiple format variants (Instagram, Steam, blog).

## Starting a new submission

Use the `/new-submission` skill — it clones `communale-2026-application/`, reinstalls dependencies, and starts a live preview. It also carries the editorial conventions (brand colors, typography, PDF-export gotchas) to follow while writing.
