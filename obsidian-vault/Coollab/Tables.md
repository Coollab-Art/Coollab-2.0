Tables as scenes, columns as keyed data: built in `256-Tables as Scenes.md`; an authored table's cells in the document, read from a tables store, in `257-Authored Tables in the Document.md`. What is decided but not built, and what is still open, of the [[Particles - Point Cloud]] and word-cloud work's Tables.

## Decided with the user, not built (to plan with the planner)

- **A cell holds its column's type exactly** (vectors, colours), not the text it holds today (a vector's components separated by spaces, `0.5 0.25`). CSV stays import and export only; large data (a book's words) comes from linked or imported files parsed at load.

## Open

- Which rule keeps a readback in the store: today every one is published until idle, so an export's frames sit in RAM until evicted. Leaning: the upload rule, adapted - a finished readback is held until the next step and published if its key is asked again.
- A split output keeps its own pin above its members (the plan said the members replace it), and recomposing deletes the members' wires rather than hiding them: the user decides.
- No value can be typed on a member pin: an unwired value member stays at its default (`TODO(Slots)` in `ui_graph`'s `compose`), since a member has no editing spec. A table column has none either (`TODO(Tables)`: `ValueMetadata` is neither `Eq` nor `Hash`, which a scene source must be).
- One pin per output on a scene node, so a scene with several outputs can be placed (the root still needs one output).
- The plan's snapshot test of a table's position column feeding a draw: a CSV now expresses a vector column (`position x`, `position y` merge, the `table` crate's `proposal.rs`), a `Vector2` of 64-bit floats converting to `vec2<f32>` on upload; a `Vector3` waits for a padded element type (`TODO(Slots)` in `buffer_data`).
- A merged `position` column is a `Vector2` / `Vector3` playing the position role, not the `Position2D` / `Position3D` once decided: a `Position*` encoding carries a unit (pixels or meters) a CSV does not say, and its buffers would need element types of their own. Keep it, or pick a unit?
- Only a command's `with_alpha` (`table.add_column`, `table.set_column`) gives a colour column alpha, besides an import's `a`: the Table tab has no control for it.
- Friction: the editor's command module `commands::table` and the scene-format crate `table` share a name, so callers alias the module (`table_commands`) or write `::table::`. Rename one (the crate `table_format`?) when it bites again.
- The implicit map ([[Scene]]'s UiNode applied to every row, `DtnForEachRow` -> `OpForEachRow`): each output pin of the mapped UiNode carries its column, so the whole Table it makes (the DataNode's one output) is not reachable from the canvas, and its rows lose their element ids: a second map down the chain is keyed by index, a sort between them re-keys every row. Carrying the input Table's columns through is the deferred append/replace dropdown; until then, carry `element_id` alone?
- Two tables with element ids are paired as an inner join, in the first one's order: a row missing from the other is left out, silently. Warn, or offer the join (left, inner) as a choice?
- What the implicit map does not take yet: a Bundle input (`pair`) wired a Table (only single-value inputs read rows), a column of another type than the input (an Integer column into a Number: no conversion runs per row, it is refused), a UiNode at a fixed update rate (refused).
- Per row, every pull plans one call per row and decides each as a pull of its own, hashing each row's elements to key it: a cached row costs a pull decision per frame. Decide the op whole when none of its columns' keys moved? Measure first (`guidelines/profiling.md`), on a table of 10k rows.
- No scene of numbers the user can place applies per row yet: every ISF works on the GPU or outputs an image (refused), and the one built-in, Keep the first rows, takes a Table whole. A math expression as a built-in scene would be the first.
- Filter (12b item 19) calls its predicate on each row through `DtnCallOnEachRow`, but its predicate gives a Bool, and `DtnForEachRow` gathers each output into a column of `csv_cell_encoding`'s kinds, which has no Bool: Bool columns first, or Filter gathers its mask another way?
- Only the test built-ins (`coollab-formats`'s `test-support` feature: Call on each row, Double x, Double z) have a function slot or fit one: a user picking Filter's predicate needs a placeable scene giving a Bool from a row's numbers (a comparison, a math expression as a built-in scene).
