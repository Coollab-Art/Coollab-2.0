# Image Loading in GUI Frameworks

*2026 March 23*

Research into how different GUI frameworks handle image loading in scrollable lists (e.g. a nodes menu with thumbnails).

## Context

The nodes menu will have many entries, each with a small thumbnail. We need to understand whether images are loaded lazily or eagerly.

## Findings

### Neither Iced nor Dioxus-Blitz does lazy image loading

- **Iced**: `Scrollable` lays out and renders all children. All `image::Handle`s are created and decoded upfront. The roadmap mentions "Primitive / Event culling" but that only skips *drawing* off-screen widgets - images are still decoded and held in memory.
- **Dioxus-Blitz**: Blitz is its own layout engine, not a browser. It doesn't get browser-level optimizations for free. Same situation as Iced.
- **Dioxus Desktop (webview)**: Would get `loading="lazy"` for free since it runs in a real browser engine.

### Browsers also load eagerly by default

Without `loading="lazy"` (introduced ~2019-2020), browsers eagerly fetch and decode all `<img>` tags regardless of viewport position. This was why JavaScript lazy-loading libraries (Intersection Observer, scroll listeners) were so popular before the native attribute existed.

### Blitz unlikely to support `loading="lazy"` soon

Blitz is pre-alpha, focused on fundamentals (events, forms, basic CSS). Lazy image loading is not on their roadmap.

## Options for the nodes menu

| Option | Effort | Benefit |
|---|---|---|
| Load everything | None | Fine if < ~200 thumbnails |
| DIY virtualization | ~50-100 lines | Only create widgets for visible items |
| Switch to webview renderer | Architecture change | Get all browser features for free |

### DIY virtualization approach

Both frameworks support the same pattern: track scroll offset, compute visible range, render only those items with spacers above/below. Dioxus-Blitz has a slight edge due to its reactive model. Main risk: whether the framework reliably exposes scroll position.

## Decision

No decision taken yet - this was exploratory research. Will revisit when implementing the nodes menu.
