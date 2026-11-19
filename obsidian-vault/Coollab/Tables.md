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
