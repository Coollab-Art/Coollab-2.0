Building word clouds in Coollab from a list of words with weights, colours and so on, optionally inside a mask image: for communication, a release's new features, or one cloud per area (mapping, procedural creation, the editor). Reference images: the "Star Wars" cloud, the light-bulb "IDEA" cloud (words nested inside the counters of big letters, words repeated to fill the shape), the "knowledge" cloud (some words rotated 90 degrees). Built on [[Tables]] (`256-Tables as Scenes.md`, `263-Table Operations.md`); the blocks it needs are reusable: rectangles and placement (quad split, fitting N images, mosaics, see [[Multiple scenes on the same screen]]), packing with an optional rotation by multiples of 90 degrees, exact [[Text]] measurement, rendering many texts in one draw.

## The plan, in three steps (each ending with its recap)

- Step 1, packing as a pure function, test-driven: occupancy grid, item shapes, seed, rotation flag -> placements
- Step 2, text measurement over a Table: the ink box, glyph masks
- Step 3, the word-cloud layout UiNode, then batched text rendering with the glyph atlas fix ([[Text]])

## Packing

- Packing works on a raster occupancy grid, as d3-cloud, Python's `wordcloud` and wordcloud2.js do: an Archimedean spiral, largest items first, each tested against the pixels already occupied
	- => NO, packing rectangles: in the light-bulb image words sit inside the holes of the D in IDEA, and in the Star Wars one small words nest between the letters of "Star" - that is glyph-level collision. Rectangles stay the interface: the layout outputs `position` + `rotation`
- The mask (the `mask` role: an optional function of a `Position2D` to a `Percentage`, the plan's `Optional<Image<Normalized>>`) is where the grid starts, so mask support is nearly free. No implicit white default: absent means "everywhere"
- An item's shape is either its box or its glyph mask
- Settings:
	- a seed: deterministic, since caching and snapshot tests need a stable result
	- weight -> size scaling: linear, sqrt or log
	- the share of horizontal words
	- repeat words to fill the shape (the light-bulb image does)
	- shrink until everything fits
	- layout in normalized space, so a 4K export doesn't lay out differently
- The algorithm families differ and share only the Rect and Table types, not the algorithm: organic spiral packing (holes allowed); subdivision (a treemap, justified rows, a quad split: the area tiled with no holes); bin packing (MaxRects, skyline). A good image mosaic is subdivision; packing images like a word cloud is the "funky" variant
- `utils::Rect` is internal to the runtime today (top-left corner, y down)
- To verify: no overlaps, everything inside the mask, deterministic for a seed, the rotation flag respected, a defined outcome when nothing fits

## Text measurement over a Table

- The ink box from `GlyphInfo` plus the glyph positions, not the advance box `OpShapeText` gives, plus a glyph mask for collision
- It writes `size` (a `Size2D`), which stays the element's local box: the layout adds `position` and `rotation`, a later UiNode may add a scale, and nothing overwrites `size`

## Layout and batched rendering

- Extend `OpTextMesher` to take a Table of (string, position, size, rotation, colour) and draw it in one mesh pass. Today it builds one centred block per layout, though each glyph already carries its own translation, scale, rotation and colour
- Blocker: the 1024x1024 glyph atlas can't hold a 300 px "Star" next to 200 words. It must grow, or text moves to SDF ([[Text]])
- Reading the mask on the CPU: an op reading the image back. It stalls, but runs only when the mask changes; a mask loaded from a file is already CPU data ([[Runtime]]'s readback during a pull)
- Data preparation: a colour picked from a palette (a `Buffer<Color>`) by row or at random
- Snapshot tests: a word cloud with and without a mask, and a batched text Table
- Text -> word frequencies (with stop words), so a changelog can be fed in directly: [[Tables]]
