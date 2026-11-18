# Render Size at the Output Boundary

*2026 June 6*

*Superseded by [253-Root Fitted to the Render Size.md](253-Root%20Fitted%20to%20the%20Render%20Size.md) - describes the old fit at the output boundary, in `Runtime::render`; the root graph now fits its own image.*

Supersedes `33-Resize Node in RuntimeGraph.md` for the question of *how* the graph output is made to match the requested render size.

## Problem

The graph output must always match the render size the caller asked for. Previously the only thing enforcing this was a compiler-injected `RtnResizeToRenderSize` node (`33-Resize Node in RuntimeGraph.md`), added in two places: `compile_switcher` for video, and `isf::pass_nodes` when an output pass had a custom WIDTH/HEIGHT. A hand-built runtime graph whose output is a raw data-source node (`LoadImage` = native file size, `VideoPlayer` = native video size) never got a resize injected.

## Decision: enforce in the runtime, at the output boundary

`Runtime::render()` fits the graph output to `render_size` after `execute_graph` returns (Fit/letterbox, Linear), via the existing `ImageData::resized()` GPU-blit path. The compiler no longer injects a resize-as-output-adapter.

Alternatives considered:
- **Keep node-injection, fix the test only** (append a resize node in the test builder, or request native size). Rejected: doesn't address the root - any naive graph still ignores render size.
- **Redefine semantics** so data-source outputs stay native and render_size only governs GPU generation. Rejected: breaks the "output always matches render_size" invariant that everything downstream (tests, export, preview) relies on.

Why the boundary beats the old node:
- One place defines the rule; it holds for *every* graph regardless of how it was built.
- It's a plain GPU blit at the boundary, avoiding the mid-graph encoder flush the old node forced (it was `NodeKind::Cpu`).

~~Known tradeoff: the boundary resize is not node-cached, so a graph whose output size differs from render_size does one extra GPU blit per frame even when nothing changed (negligible - the surface blit already runs every frame).~~ The fitted image is now kept in the store under its source's key and the size (`ImageData::fitted_to_render_size`), so a still graph fits it once. Caching idea and the "downscale video earlier" idea are parked in the Obsidian vault, not here.

## Decision: one placement implementation

There were two parallel copies of the letterbox/placement math (`compute_destination_rect` in `image_data.rs` and `letterbox` in `render_loop.rs`). Collapsed into a single `ResizePlacement::destination_rect`, now used by `ImageData::resized`, the boundary fit, and the surface blit. Goal: identical fit behaviour on every path so users never see a placement differ between the live window and an export.

Interface design, settled after some back-and-forth:
- **Source = aspect ratio only.** Placement depends on the source solely through its aspect ratio, so the signature asks for exactly that (`source_aspect_ratio: f32`), not a size. Earlier drafts passed a full `ImageSize` (or the `(aspect, 1.0)` hack); both ask for more than the function uses.
- **Destination = a `Rect<f32>`, result is absolute.** Taking the destination as a positioned rect (not just width/height) lets the function return a rect already in the destination's coordinate space, so the surface-blit caller no longer hand-translates by the viewport offset. To support this cleanly, `Rect` gained `Copy` and a `Rect::from_size` constructor.
- **`Rect`'s `(x, y)` corner is now defined as top-left** (pixel space, y-down), not an enum-tagged anchor. An enum anchor was rejected: it would force every reader and every rect operation to normalize the anchor first, for a convention that is really fixed codebase-wide. Center-origin was rejected for this type because all consumers (wgpu viewport, textures, blit) are top-left pixel space; a rotatable/center-based element is not an axis-aligned `Rect` anyway and belongs in a future transform/quad type.

## Decision: repurpose the node into `RtnResizeImage`

With the boundary owning output-fit, `RtnResizeToRenderSize` had no injector left. Rather than delete it (and lose the placement x filter snapshot coverage), it became a general-purpose `RtnResizeImage` with an explicit `target_size: ImageSize` - a deliberate in-graph resize to a chosen resolution, no longer tied to render_size (`version()` hashes `target_size`). The `resize_to_render_size` test became `resize_image`. Future: allow `target_size` to be render-size-relative expressions (an in-code TODO marks where the test hardcodes it pending the variable refactor). *Update: `83-Node Parameters as Variables.md` delivered the first step - ~~`target_size` is now `ResizeTarget { Fixed(ImageSize) | RenderSize }`, the test uses `RenderSize` (reads ambient `ctx.render_size`),~~ `target_size` is now an `ImageSize` pin, the test feeds it the render size role parameter (`249-Role Parameters.md`), and the hardcoded `case.width/height` is gone.*

## Naming: target vs destination

Kept as two distinct words rather than collapsing to one: **target** = the size/resolution you're aiming for (`resized(target_size)`, `RtnResizeImageDesc.target_size`); **destination** = where content lands in space (the blit `dst`/`destination_area`/`dst_rect`/`dst_view` family, paired with `src`). "render target" and ISF `TARGET` stay "target" - both are domain-standard and were never the inconsistency.
