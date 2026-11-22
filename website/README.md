# website/

Coollab website. Docusaurus 3.x classic preset, content under `content/`, custom React in `src/`. Deployed to Cloudflare Pages by the GitHub Actions workflow at [.github/workflows/deploy-website.yml](../.github/workflows/deploy-website.yml). See `post-mortems/76-Website Deploy.md` for the hosting / deploy decisions.

## Common commands

```powershell
npm install
npm run start    # dev server at http://localhost:3000 (HMR; no _redirects)
npm run build    # production build into website/build/
```

## Server-side endpoints (Cloudflare Pages Functions)

`functions/` holds server-side endpoints deployed alongside the static site (wrangler picks the folder up because the deploy workflow runs from `website/`). They exist to keep secrets out of the browser - e.g. `functions/api/playlist.js` serves the tutorials playlist using the `YOUTUBE_API_KEY` secret. These endpoints don't run under `npm run start`/`serve` - components that call them must degrade gracefully (the playlist falls back to the plain YouTube embed).

`functions/api/feedback.js` receives the bug reports and feedback the editor sends: it stores them in the `FEEDBACK` R2 bucket and posts a short notice through the `DISCORD_FEEDBACK_WEBHOOK` secret, both set on the Pages project in the Cloudflare dashboard, along with the bucket's lifecycle rule deleting reports after 2 months. What it receives is described to users on [the privacy page](src/pages/Privacy.md): change both together. It takes reports of up to 25 MB, at most 300 a day, counted from the bucket itself (a flood costs a bounded amount; the editor then offers to save the report as a .zip), and refuses a log that isn't gzip or that says it unpacks to over 64 MB (512 MB for a performance report). That size is the gzip trailer's claim, which a crafted file can fake, so unpack a log with a cap when reading it - `gzip -dc log.txt.gz | head -c 100M`. To read the reports: `python scripts/fetch_report.py [<id>]` lists the latest, or downloads one into `private/reports/<id>/` with its parts unpacked (it needs a read-only R2 API token for the bucket, in the `COOLLAB_R2_ACCOUNT_ID`, `COOLLAB_R2_ACCESS_KEY_ID` and `COOLLAB_R2_SECRET_ACCESS_KEY` user environment variables), and `--delete <id>` deletes one (with a read-write token of its own, `COOLLAB_R2_WRITE_ACCESS_KEY_ID` and `COOLLAB_R2_WRITE_SECRET_ACCESS_KEY`, so that nothing else can delete); or in the Cloudflare dashboard, search for R2, open the `coollab-feedback` bucket. Each report is a folder named after its number (`2026-10-18-1a2b3c4d`, the one the user was shown and the Discord notice gives), holding `report.json` and, for a bug, `log.txt.gz`, maybe `project.zip` (a project folder the editor opens once unzipped) and maybe `performance.json.gz` (a performance report the user recorded, unpacked with the same cap); erasing a report on request is deleting its folder (`--delete`). Its tests run with `npm run test:functions` (Node's own test runner, no dependency), which the deploy workflow runs before building.

## Page metadata

Frontmatter `image:` doubles as the social-share preview AND the card thumbnail wherever this page is listed. Ideally set on every doc, but in practice we only require it on:

- **Main pages** (top-level sections like `/Examples`, `/Contribute`, `/Download`, `/Gallery`, `/Tutorials`) - use a **fullscreen screenshot of the page itself**, saved at `/img/page-<name>.webp`. Captures what the visitor will actually see when they land.
- **Example project pages** - use the project's thumbnail (auto-handled by `example-projects-plugin.js`, which reads from `/img/example-project-thumbnails/<slug>.<ext>`).
- **Blog posts** - use the post's cover image (the one shown at the top of the article or featured in its hero block), saved next to other blog assets under `/img/blog/<slug>/`. For writing the post itself (content conventions + Docusaurus mechanics), see [communication/blog-posts.md](../communication/blog-posts.md).

For deeper docs (individual tutorial steps, sub-pages) it's nice-to-have but skip if no good image is handy - they inherit the parent section's screenshot via Docusaurus defaults.

## Visual style

The site has a small set of design rules that everything should follow so cards, buttons, and images feel consistent. **When in doubt, read this section before adding a new component.**

### Brand colors

The three brand colors are defined as CSS variables in [src/css/custom.css](src/css/custom.css) and as JS constants in [src/components/brandColor.js](src/components/brandColor.js). Always reference them - never hardcode the hex values.

| Color  | Hex       | CSS var                                 | JS constant                         |
| ------ | --------- | --------------------------------------- | ----------------------------------- |
| Peach  | `#f4ad7f` | `--brand-peach` / `--brand-peach-rgb`   | `BRAND.peach` / `BRAND_RGB.peach`   |
| Purple | `#8656d7` | `--brand-purple` / `--brand-purple-rgb` | `BRAND.purple` / `BRAND_RGB.purple` |
| Blue   | `#30a7f5` | `--brand-blue` / `--brand-blue-rgb`     | `BRAND.blue` / `BRAND_RGB.blue`     |

The `*-rgb` variants give the bare `r, g, b` triplet (no `rgb()` wrapper) so they can be slotted into `rgba(var(--brand-purple-rgb), 0.28)` with a custom alpha - used for tinted shadows and translucent fills.

The full Coollab signature is the gradient peach -> purple -> blue: `var(--coollab-gradient)` (90deg) or `var(--coollab-gradient-vertical)` (180deg).

### Color contrast and inclusive color (IMPORTANT)

Two rules, both non-negotiable. They apply to the website *and* to communication deliverables (social cards, submissions).

**1. Never use the brand purple for text or icons - use the text-safe variant.**

On our dark backgrounds the three brand colors are wildly unequal: peach is **7.9:1**, blue **5.7:1**, and purple only **3.1:1** - which fails WCAG AA (4.5:1) for normal text. So purple is split in two:

| Use | CSS | JS |
| --- | --- | --- |
| **Graphics** - borders, shadows, gradients, fills, stripes | `--brand-purple` / `--brand-purple-rgb`, `--card-brand-rgb` | `BRAND.purple` |
| **Text and icons** - anything with `color:` | `--brand-purple-text` / `--brand-purple-text-rgb`, `--card-brand-text-rgb` | `BRAND_TEXT.purple`, or `textSafe(hex)` |

`textSafe()` maps the brand purple to its accessible variant and passes any other color through, so components that receive an arbitrary `accentColor` prop can call it unconditionally (see `TextBlock`, `LiveVisualsCards`). Peach and blue already pass, so their variants are identical - the three still read as a set.

This includes **inline colors in MDX content** - write `<b style={{color: BRAND_TEXT.peach}}>`, never `BRAND.peach`, in `content/` and `blog/` pages. Always `BRAND_TEXT` for `color:`, so a stray `BRAND.` inside a `style` is greppable as a bug. (Careful: WCAG counts bold text ≥18.66px as "large" and lets it pass at 3:1, so an automated contrast check alone will *not* catch purple in a `<b>` - the rule is what catches it.)

`coollab-card-cycle` sets both `--card-brand-rgb` and `--card-brand-text-rgb` together. If you instead set `--card-brand-rgb` **inline** on an element whose text uses the accent, set the text var too - otherwise it falls back to the purple default and a peach card gets purple text.

**Don't "fix" this by lightening the brand purple globally.** Counter-intuitively, lightening it makes things *worse* for color-blind viewers: at `#AF90E5` the purple becomes near-identical to our blue under protanopia (Lab ΔE 4.7, i.e. indistinguishable). Purple and blue are adjacent hues and red-green color blindness collapses them at any lightness. And lightening the purple inside the gradient would flatten the whole Coollab signature.

**2. Never let color be the only carrier of meaning.**

Because purple and blue *do* converge for red-green color blindness (~8% of men), anything colored must also be distinguishable without color - a number, a label, an icon, or a position. The announcement cards are the model: each pillar has a `01 / 02 / 03` prefix and a title, so the color is pure decoration and its confusability costs nothing.

**Checking it:** don't eyeball contrast. Compute it, and judge "large text" by the size the reader actually sees - a 1080px social card is displayed ~390pt wide on a phone, so multiply by ~0.36 first. `--coollab-accent-color` (blue, used for links) and `--color-ink-mute`-style muted grays are the other values worth re-checking whenever they change.

### Hover effect (the universal pattern)

Most interactive elements on the site share the same hover behavior:

1. **Lift** - `transform: translateY(-4px)`
2. **Brand-tinted drop shadow** - `filter: drop-shadow(0 8px 16px rgba(var(--card-brand-rgb), 0.45))`
3. **Border color change** - `var(--coollab-border-subtle)` at rest -> `rgb(var(--card-brand-rgb))` on hover

This is wrapped in shared utility classes in [src/css/custom.css](src/css/custom.css):

- **`coollab-card-fancy`** - applies the lift + drop-shadow on hover. Reads `--card-brand-rgb` for the shadow tint.
- **`coollab-card-cycle`** - adds a `:nth-child(3n+1/2/3)` rule that cycles `--card-brand-rgb` peach -> purple -> blue across siblings. Only works when the elements are direct siblings under the same parent.
- **`coollab-hover-border`** - transparent 1px border at rest, brand color on hover. No layout shift.
- **`coollab-card-img-zoom`** - opt-in `scale(1.03)` on an image when its `.coollab-card-fancy` parent is hovered. Used sparingly - most cards just lift, the image inside doesn't zoom.

The standard resting border color is `var(--coollab-border-subtle)` (a subtle 14%-white). Use it on any card-like component so the whole site shares one resting tone.

Use **`filter: drop-shadow()`, not `box-shadow`** for the lifted shadow. `box-shadow` renders from the layout box and gets desynced when the element transforms (scaled or translated); `filter` is applied after the transform, so the shadow visually follows.

### Setting the brand color on a card

Three ways, pick whichever fits:

1. **Cycle via siblings** - add `coollab-card-cycle` to the element and let `:nth-child` pick the color based on position in its parent. Use this for grids/lists of identical cards (blog index, Examples grid, Gallery, contributor list).
2. **Explicit per-element via React prop** - pass `accentColor={BRAND.peach}` to a component that forwards it as an inline `--card-brand-rgb` CSS var (see `BigButton`, `HoverImage`, `TextBlock`). Use this when each card has a designated color (per-pillar on the announcement, per-platform on the Download buttons).
3. **Inline CSS var** - `style={{ "--card-brand-rgb": BRAND_RGB.purple }}` directly on the wrapper. Use this for one-off wrappers (the homepage YouTube embeds).

Default fallback (no var set anywhere) is purple - defined on `.coollab-card-fancy` itself.

### Borders at rest

- **Subtle white** - `1px solid var(--coollab-border-subtle)` for cards on dark backgrounds (blog cards, Examples, Gallery, Contributors, LiveVisualsCards, Contribute main page CardList). The pattern is "subtle at rest, brand-colored on hover".
- **Transparent** - `1px solid transparent` for big images / YouTube embeds where a border at rest would compete with the image content (HoverImage, TextBlock image wrappers). Use with `coollab-hover-border` so the brand color shows up only on hover, with no layout shift.

The hover border color always comes from `rgb(var(--card-brand-rgb))`.

### Border thickness

Default is `1px`. Bump to `2-3px` only when the image inside is bright/saturated enough that a thin border doesn't read against the edge - e.g. announcement images with their baked-in gradient overlay use 2px (see `.featured .imageHoverWrap` in [src/components/TextBlock.module.css](src/components/TextBlock.module.css)).

### Image hover treatments

For card-like images on the site, wrap the `<img>` in an `overflow: hidden` div with rounded corners. The div carries `coollab-card-fancy` + (optionally) `coollab-hover-border`. Existing wrappers worth reusing:

- **`<HoverImage>`** - for big page images. Has `accentColor` prop.
- **`<HoverVideo>`** - a video that behaves like a still until hovered: rests paused on its first frame, plays on hover, and pauses again *exactly where it got to*, so the next hover carries on. Same border treatment as `HoverImage`, and it pauses itself when scrolled out of view. Use it instead of an animated GIF: a GIF's playback position isn't reachable from the DOM (it can't be paused, and a hidden one keeps running, so it jumps on the second hover), and the video is ~20x smaller. Encode with `ffmpeg` from a frame sequence: `cargo xtask preview --ping-pong --out <dir-with-no-extension>` writes numbered PNGs, already holding each turning point so the sweep settles before reversing. Its `--fps` is the clock rate as well as the playback rate, so encode at the same number you passed. It has no `startTime` - the resting frame is the clip's first frame, deliberately (see the gotcha below).
- **`<TextBlock>`** - image + text row, used in the announcement and the Contribute pages. Has `accentColor`, `large`, `gradientOverlay`, `bare` props. `bare` skips the wrapper for non-square logos.
- **`<BlogCard>`** - blog list card. Shared between `BlogListPage` and `BlogTagsPostsPage`.

### Exceptions to the lift

Some elements break from the standard `translateY(-4px)`:

- **BigButton** - overrides to `transform: none` on hover. Lifting a button shifts its click target, making it harder to click while the mouse is already on it. The drop-shadow + brand-colored border still apply.
- **ImageGrid tiles** (Tons of effects) - overrides to `transform: scale(1.15)` + `z-index: 10` + a centered glow instead of an offset shadow. Lifting individual tiles in a tight zero-gap grid would leave visible holes.

### Image bottom corners

The global `.markdown img { border-radius: var(--radius-mid) }` rule adds rounded corners to every image inside `.markdown` content. When a card image lives inside a wrapper with its own `overflow: hidden` clip, the image's rounded corners can disagree with the wrapper's inner-clip curve, leaving a visible gap between them. Cancel it on the inner image with a class that has higher specificity than `.markdown img`:

```css
.imageHoverWrap .imageInner {
  border-radius: 0;
}
```

(See `ExampleProjectCard.module.css` and `TextBlock.module.css` for examples.)

### Orthogonal props on TextBlock

`TextBlock` has three independent visual props - keep them that way rather than overloading one to mean multiple things:

- `large` - image dimensions only (320px vs 150px height).
- `featured` - "this block is the hero / announcement variant". Colors the title in the brand accent and bumps the image border to 3px so it reads against bright overlay images.
- `bare` - render the raw image without the hover wrapper. For non-square / transparent logos.

The announcement post passes `large featured` together; Contribute pages pass neither. They could be used separately if a future page wants only one effect.

`media` is the escape hatch for an image slot that isn't one plain picture - several of them side by side, or a `<HoverVideo>`. It takes a node, lays the children out in a row that shares the column equally (so two squares always fit however narrow it gets), and adds no hover wrapper of its own, since whatever you pass brings its own. `imgSrc` is ignored when it's set. The ISF post's transitions section is the example.

**The first child of a TextBlock must be the section heading** (a markdown `##`). The component splits it out of the children into its own CSS grid area so the layout can reorder per breakpoint (desktop: image beside title-over-body; mobile: title, then image, then body). It must stay a *markdown* heading - not a prop - so it keeps feeding the right-sidebar TOC, gets a real anchor, and stays visible to Docusaurus's broken-anchor check.

### CSS modules vs custom.css

- **Component-specific styles** -> CSS module next to the component (e.g. `HoverImage.module.css`).
- **Cross-cutting utilities** that several components compose -> global classes in `custom.css` (`coollab-card-fancy`, `coollab-card-cycle`, etc.).
- **Global selectors** affecting Docusaurus theme elements (`.navbar`, `.menu__link`, etc.) -> `custom.css`.

**Watch the load order**: CSS modules load *after* `custom.css`. If a CSS module sets a `transition` (or any other "shorthand" property) on the same element where a shared utility also declares one, the module's rule wins entirely - they don't merge. Solution: declare the full transition list in the shared utility (it now covers `transform`, `filter`, `border-color`, `background`, `color`) and don't re-declare `transition` locally unless you really need a different timing.

## Gotchas

- **`displayed_sidebar: null`, not `false`** - frontmatter to hide the sidebar entirely uses YAML null. Also disables pagination as a side-effect.
- **`docItemCol` clamps content to 75% width** - our [src/theme/DocItem/Layout/](src/theme/DocItem/Layout/) swizzle applies `.docItemCol` (max-width 75%) whenever `hide_table_of_contents` isn't true, even on pages with no headings (no right TOC). Result: empty gap on the right. Per-page workaround: `hide_table_of_contents: true` in the frontmatter. Cleaner fix would be to change the swizzle condition so the clamp only applies when a TOC actually renders.
- **Cross-origin downloads must not use `target="_blank"`** - use `<LinkDownload>` (a plain `<a href download>`), not `<LinkExternal>`. The browser respects GitHub's `Content-Disposition: attachment` and downloads in-place from the same tab. `target="_blank"` opens a new tab to start the download then auto-closes it - a visible flash. See `post-mortems/76-Website Deploy.md`.
- **A row-spanning grid item inflates the rows it spans, which moves gaps around** - if an item spans two rows and is taller than their content, grid distributes the leftover height *into* those rows; `align-items: center` then centres each row's content inside its now-oversized track, so the visual gap between them grows with the slack. That is why `TextBlock`'s title-to-body gap used to change per block. Fix: empty `1fr` spacer rows above and below the pair, so the slack lands there and the content rows stay at content height. See `170-Hover Video Previews.md`.
- **An `auto` grid track will not shrink below its content; `minmax(0, auto)` will** - so `1fr auto` lets the `auto` side win every squeeze and the `1fr` side collapse. When the text must stay readable, floor *it* and let the images give: `minmax(var(--text-min-width), 1fr) minmax(0, auto)`.
- **Don't seek a `<video>` to a resting frame on load - encode it to start there** - `currentTime = x` on `loadedmetadata` races the metadata, and served from cache that event has usually already fired before React can attach a handler, so the video sits on frame 0 instead. There is no reliable event to wait for. Export the clip beginning on the frame you want shown; to show two different resting frames of one transition, export it twice with `startImage`/`endImage` swapped. See `170-Hover Video Previews.md`.
- **`box-shadow` desyncs from transforms** - `box-shadow` is rendered from the layout box, not the visual transformed box. When an element is scaled or translated on hover, the shadow stays at the original position/size. Use `filter: drop-shadow()` instead - it follows the visual.
- **`.markdown img { border-radius }` leaks into card images** - the global rule from `custom.css` rounds every `<img>` inside markdown content. If you wrap an image in a clipped/rounded card wrapper, also reset the image's own `border-radius: 0` via a 2-class selector to outrank `.markdown img`.
- **CSS modules override shared transitions** - the `transition` property doesn't merge across rules - last wins. CSS modules load after `custom.css`, so a module rule declaring `transition` on the same element kills the shared `.coollab-card-fancy` transition. Either include the full transition list in the module, or don't declare `transition` locally at all.
- **Announcement image overlay is baked in** - the three pillar images at `static/img/blog/coollab-2-announcement/{vjing,outputs,effects}.jpg` have the Coollab gradient + color-dodge blend pre-applied via [bake_overlay.py](../communication/deliverables/2-Coollab-2-0-Announcement/bake_overlay.py). Source PNGs sit next to the script under `images/` (shared with the Instagram carousel); the raw full-size originals live on the team Google Drive. Re-run the script (changing `OPACITY` or `TARGET_WIDTH`) to regenerate. Don't apply the CSS `gradientOverlay` prop on top of these or the effect will double up.
