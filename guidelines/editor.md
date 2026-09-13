# Editor - Rules and Gotchas

On-demand deep-dive for the `editor` app (egui/winit UI, docking, node graph). Read before touching editor widgets, the node graph, or the egui/wgpu render loop. Part of the guidelines set; `GENERAL.md` holds the always-on rules.

The node graph is `egui-snarl` (forked, `src-external/egui-snarl`) and the docking is `egui_dock`. Why those, and why the fork exists, is in `172-Editor UI Libraries.md`.

## Gotchas

- **Widget ids inside a dock tab must not be positional** - `egui_dock` keys each tab's content `Ui` off `TabViewer::id` (mandatory since 0.21). Return something derived from the tab's identity, never from where it currently sits: a positional id flips between egui's two render passes when the dock re-lays-out, and every widget id nested inside the tab flips with it, producing a `Widget rect changed id between passes` warning per widget. This was the root cause of a long-standing warning storm in the node graph.
- **Popups render on their own, untransformed layer** - so a popup anchored to a rect inside a transformed sublayer (anything drawn by snarl, which pans and zooms via `set_transform_layer`) lands in world space and stays there while the content moves away from it. Convert the anchor with `Context::layer_transform_to_global(ui.layer_id())` before handing it to `Popup`. The same applies to any absolute position handed to an `Area`.
- **`ui.rect_contains_pointer` is not transform-aware on snarl's sublayer** - use a `Sense::hover()` scope and read the `Response` instead, which goes through egui's transform-aware hit-testing.
- **Snarl persists pan/zoom as a graph-space -> *screen*-space transform** - it is anchored to absolute screen coordinates, not to the panel hosting it, so the graph slides when its dock tab is moved or resized. `NodeGraphState::show` compensates by tracking the viewport origin and amending the transform through the `SnarlViewer::current_transform` hook, which snarl calls right after loading the stored transform.
- **`TexturesDelta` asserts on drop that every delta was consumed** - iterating it by reference and leaving it populated panics in debug. Drain both halves. Note each id maps to a *sequence* of deltas to apply in order (not one), and `free` is a `HashSet`, not a `Vec`.
- **egui renders shadows by CPU-rasterising a blurred rect per shape** - cost scales linearly with the number of shapes, so a drop shadow per node becomes noticeable while dragging a graph with 100+ nodes on screen. The node style deliberately has none.
- **A 1px stroke rounds to a different pixel than the fill at fractional zoom** - which is why nodes have no border stroke: at some zoom levels a gap appears between the stroke and the header fill. The selection indicator sidesteps this by drawing a `StrokeKind::Middle` stroke on the node's own rect and corner radius, so there is no two-shape boundary to misalign.
