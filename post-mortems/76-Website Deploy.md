# Website Deploy

*2026 May 23*

Phase 3 of the monorepo migration: moving the Docusaurus website out of the legacy `coollab-art/Coollab` repo into `website/` in the main monorepo and putting it on a host. Three decisions stacked on each other; the host pick locked us into the submodule and file-size constraints below.

## Choosing a host

The monorepo is private until summer 2026, which knocked out the obvious option.

- **GitHub Pages on a public repo** - free, ideal eventually, but requires the repo to be public. Out for now; revisit in summer 2026.
- **GitHub Pages from a private repo** - requires GitHub Pro ($4/mo personal) or Team ($4/mo per org seat). Not worth paying for what other hosts give free.
- **Cloudflare Pages** - chosen. Free with **unmetered bandwidth**, supports private GitHub repos, auto-detects Docusaurus, fast global CDN, free SSL + custom domain. Free-tier caveats below.
- **Netlify** - solid DX, but **metered bandwidth** (100 GB/mo, then $55 per 100 GB overage). Surprise-bill risk if a tutorial post lands well.
- **Vercel Hobby** - comparable feature set but also metered bandwidth (100 GB/mo). No specific advantage over Cloudflare for static-site hosting.

Plan B for when 2.0 goes public in summer 2026: flip to GitHub Pages. Same Docusaurus output works on either host; the migration is a `wrangler` -> `actions/deploy-pages` swap in the workflow file.

## Submodule auth on Cloudflare Pages

Cloudflare's git integration uses a GitHub App installation token to clone. That token authenticates the **top-level clone** but is **not propagated to submodule fetches** - git's submodule update step runs without credentials and fails on any private submodule.

The monorepo has three submodules: `src-external/egui-snarl` (public, fine), `src-external/wgpu` (public, fine), `obsidian-vault/Coollab/private-notes` (private - fails with `could not read Username for 'https://github.com'`).

Granting the Cloudflare GitHub App access to `private-notes` does NOT fix it - the token still isn't reused for submodule clones. Confirmed via build log. There's no documented `DISABLE_SUBMODULES` env var; Claude confabulated one initially and was wrong.

Three paths considered:

- **Path A - Drop the submodule, gitignore the path.** Clean architecturally: `private-notes/` becomes a sibling clone, devs run `git clone` twice. No CI cred plumbing. Rejected because it forces a workflow change on every dev for a problem caused by one specific CI provider.
- **Path B - Inject a PAT via `GIT_CONFIG_PARAMETERS`.** Set `url.https://x-access-token:<PAT>@github.com/.insteadOf=https://github.com/` to make submodule clones authenticate. Works, but PAT lives in cleartext in a Cloudflare env var, needs rotation, and ties website deploy to a personal credential.
- **Path C - Move the build to GitHub Actions, deploy to Cloudflare via `wrangler pages deploy`.** Chosen. The website build only reads from `website/`, so `actions/checkout@v4` is configured with `submodules: false` (its default) and the submodule never enters the runner's filesystem. Cloudflare's git integration is disconnected and the project runs as a direct-upload target. Trade-off: ~30 lines of YAML in `.github/workflows/deploy-website.yml`, and no PR preview deployments (acceptable for now). Bonus: the same workflow pattern will scale to other CI we add later (tests, launcher builds).

## Cloudflare Pages 25 MB file cap

Free-tier hard limit, per file. One demo thumbnail (`chromatic-aberration.gif`, 1920×1080 @ 25fps) was 32 MB and blocked the first deploy.

Considered:
- **Switch host to dodge the cap** - would surrender unmetered bandwidth for one file. Disproportionate.
- **Host the binary on an external service (R2, Imgur)** - viable but introduces external dependency and breaks the "copy from `static/` works" mental model.
- **Compress the GIF - chosen.** Used `ffmpeg` with `palettegen`/`paletteuse` to drop to 1080p @ 15fps with sierra dither: 32 MB -> 22.6 MB. The other oversize GIFs (`particles.gif` 21 MB, `space-noise.gif` 14 MB) were already under cap; `particles.gif` was re-encoded to 8.7 MB anyway as bandwidth hygiene. `suns.gif` was already well-optimized at source - recompression made it bigger, kept the original.

The lesson for future thumbnails: animated GIFs of long-running visuals balloon fast. Author at ≤720p @ 15fps unless the source genuinely benefits from more.

## Pinned-tab quirk in Zen / Firefox

Cross-origin links from a pinned tab open in a new window - pinned tabs refuse to navigate away from their "home" origin. The launcher download buttons point at `github.com`, so a pinned `coollab-art.com` tab opens a transient window when downloading.

Considered using Cloudflare's `_redirects` file to make the click same-origin (`/download/...` -> 302 -> GitHub). Rejected as Cloudflare-specific - would silently break the day we move back to GitHub Pages. Accepted as a known minor UX quirk instead.
