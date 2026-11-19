Tables as scenes, columns as keyed data: built in `256-Tables as Scenes.md`. What is decided but not built, and what is still open, of the [[Particles - Point Cloud]] and word-cloud work's Tables.

## Decided with the user, not built (to plan with the planner)

- **A table's stored format is our own, not CSV**, so it holds every type exactly (vectors, colours). Leaning: a text columnar format (JSON or RON, one array per column, a vector cell `[0.5, 0.25]`): readable, diffable, syncs well through a shared folder. Rejected: a binary format - fast and compact, but not diffable nor hand-editable, and a sync client re-uploads the whole file on every edit. CSV stays import and export only; large data (a book's words) comes from linked or imported files parsed at load.
- **A cell edit is a per-cell CRDT edit** in the document, not a rewrite of the whole rows text as `8109c18f` does: the plan's accepted gap is reversed.
- **Text columns as one bytes buffer plus offsets** (Arrow's layout): UTF-8 checked once when the column is built, read as `&str` slices with no allocation, built through a column builder, CPU-only (shaping and measuring text run there). `BufferData`'s CPU content gains a variable-size variant with its own accessor; typed access refuses it. Dictionary encoding (each distinct word once) only if a profile asks.
- **A CSV import applies one rule, never proposes a schema to confirm**: the user fixes it later in the table view (that UI is not a priority). Headers `position x`, `position y`, `position z` merge into one vector column; also `position.x` / `position_x`, and `color r/g/b/a`. Two parts give a `Vector2`, or a `Position2D` when the stem plays the position role; three a `Vector3` / `Position3D`; `r/g/b(/a)` an `SdrColor`.

## Open

- Which rule keeps a readback in the store: today every one is published until idle, so an export's frames sit in RAM until evicted. Leaning: the upload rule, adapted - a finished readback is held until the next step and published if its key is asked again.
- A split output keeps its own pin above its members (the plan said the members replace it), and recomposing deletes the members' wires rather than hiding them: the user decides.
- No value can be typed on a member pin: an unwired value member stays at its default (`TODO(Slots)` in `ui_graph`'s `compose`), since a member has no editing spec. A table column has none either (`TODO(Tables)`: `ValueMetadata` is neither `Eq` nor `Hash`, which a scene source must be).
- One pin per output on a scene node, so a scene with several outputs can be placed (the root still needs one output).
- The plan's snapshot test of a table's position column feeding a draw waits for a vector column a CSV can express (the import rule above).
- Friction: the editor's command module `commands::table` and the scene-format crate `table` share a name, so callers alias the module (`table_commands`) or write `::table::`. Rename one (the crate `table_format`?) when it bites again.
