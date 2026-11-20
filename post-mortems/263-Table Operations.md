# Table Operations

*2026 November 20*

A Table could be loaded and drawn, but not worked on. Now a table wired into an input taking one row's value runs the UiNode once per row (`DtnForEachRow`, `OpForEachRow`), and four built-in scenes (`261-Built-In Scenes.md`) work on any table: Keep the first rows, Sort, Filter, Add columns, all reordering or cutting columns through one gather op (`OpGatherElements`, `BufferData::gathered`).

## Alternatives considered

**The map is implicit, vs a Map UiNode (decided with the user).** Wiring a table into an input that takes one value is what plugging a table means: the inputs wired to a table are per row, those wired to a single value shared, and the output is a table, one column per output. A Map UiNode would add a step every time for something a wire already says. An input taking the whole table still takes it as is: step 11's matching decides (`SlotType::row_source_for`), never a guess. The editor draws a mapped wire double.

**Each row's call keyed by its element id, vs by its index.** A row's call path is `CallIndex::Repeated(key)`, its `element_id` when the table has one, so its state and cached outputs follow it through a sort; by index, sorting would hand every row another's state. Without ids it keys by index.

**Two tables paired by element id, else by index with equal counts.** When every table has ids, rows pair by id in the first table's order, one missing from another table left out (an inner join); otherwise by index, a different count being a user error naming both inputs. Add columns pairs its two tables by the same rules (`row_pairing.rs`, shared).

**What a map refuses.** An image output and GPU work in the body (a column of images is the undesigned "columns holding references"), a fixed update rate, and any conversion per row: each a user error.

**One gather op, vs an operation per table op.** Sort computes a permutation (`OpSortOrder`, stable both ways), Filter the indices whose predicate is true (`OpIndicesOfTrue`), Add columns its pairing (`OpPairRows`), and each column, CPU, text or GPU (a compute pass, one word per invocation), is gathered at those indices, table-wide values passing through. A reorder written per operation and per residency would be the same code four times.

**Sort's key named by a Text input read at runtime, vs a dropdown of the table's columns.** An input's editing spec is fixed by its interface and cannot follow what its generic input is bound to, so no dropdown can list the columns yet (`TODO(Tables)` on the Sort built-in scene's `sort_interface`). Read while the frame runs, changing the key or the order recompiles nothing; a key naming no column is a user error listing them.

**Bool columns, CPU only.** A predicate gives a Bool, so a column holds them, one byte each (`BoolByte`, since reading a `bool` from raw bytes is unsound). A shader array has no byte type, and binding one as `array<u32>` would need the reflection to read a `u32` array as Bools: not needed yet.
