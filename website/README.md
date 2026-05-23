# website/

Coollab website. Docusaurus 3.x classic preset, content under `content/`, custom React in `src/`. Deployed to Cloudflare Pages by the GitHub Actions workflow at [.github/workflows/deploy-website.yml](../.github/workflows/deploy-website.yml). See `post-mortems/76-Website Deploy.md` for the hosting / deploy decisions.

## Common commands

```powershell
npm install
npm run start    # dev server at http://localhost:3000 (HMR; no _redirects)
npm run build    # production build into website/build/
```

## Gotchas

- **`displayed_sidebar: null`, not `false`** - frontmatter to hide the sidebar entirely uses YAML null. Also disables pagination as a side-effect.
- **`docItemCol` clamps content to 75% width** - our [src/theme/DocItem/Layout/](src/theme/DocItem/Layout/) swizzle applies `.docItemCol` (max-width 75%) whenever `hide_table_of_contents` isn't true, even on pages with no headings (no right TOC). Result: empty gap on the right. Per-page workaround: `hide_table_of_contents: true` in the frontmatter. Cleaner fix would be to change the swizzle condition so the clamp only applies when a TOC actually renders.
- **Cross-origin downloads must not use `target="_blank"`** - use `<LinkDownload>` (a plain `<a href download>`), not `<LinkExternal>`. The browser respects GitHub's `Content-Disposition: attachment` and downloads in-place from the same tab. `target="_blank"` opens a new tab to start the download then auto-closes it - a visible flash. See `post-mortems/76-Website Deploy.md`.
