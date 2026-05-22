# AGENTS.md Convention

*2026 May 21*

Project rules used to live in a single `CLAUDE.md`. Split into three files:

- **`AGENTS.md`** — canonical: conventions, coding guidelines, architecture, gotchas. Read by AI agents following the cross-vendor `AGENTS.md` convention (Cursor, Aider, others).
- **`CLAUDE.md`** — one-line `@AGENTS.md` import. Exists for Claude Code's auto-load-by-exact-name.
- **`GETTING_STARTED.md`** — first-time setup only (clone, FFmpeg install). Deliberately not in AGENTS.md: one-time human-only work shouldn't earn agent context tokens every conversation.

## Alternatives considered

- **Keep single `CLAUDE.md`.** Rejected: misses the cross-vendor `AGENTS.md` convention; renaming the file would break Claude Code's exact-name auto-load.
- **`GETTING_STARTED.md` canonical, `AGENTS.md` @-imports it** (initial proposal). Rejected: the canonical filename should match the cross-vendor convention, not GitHub's contributing flow.
- **Rename `CLAUDE.md` → `AGENTS.md`** (drop `CLAUDE.md` entirely). Rejected: silently breaks Claude Code's auto-load by exact filename.

## docs/Dev/README.md audit and delete

Salvageable content (apps overview, Linux/macOS FFmpeg commands, test `--file`/`--folder` filters) folded into `AGENTS.md` and `GETTING_STARTED.md`; the file was deleted. Dropped outright: outdated paths (`src-apps`/`src-packages`), nonexistent apps (`player`, `launcher`), Dioxus-era tailwind/rsx IDE setup, Svelte-era Variable workflow, shadcn pointer.

## Kebab-case naming

Renamed `Post-Mortems/` → `post-mortems/` and `Communale-2026/` → `communale-2026/` to match the existing `src/` / `docs/` style. New folders introduced in the same migration (`communication/`, `private/`) use kebab-case from the start.
