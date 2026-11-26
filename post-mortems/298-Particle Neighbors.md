# Particle Neighbors

*2026 November 26*

Step 8c of the particle plan let a particle read its neighbours: a rule declares ~~`needs: [{neighbors: {radius}}]`~~ `needs: [{neighbors: {reach: {radius: ..}}}]` (step 8d, which added `reach: "touching"`) and an `interact(p, other)` stage whose results are summed for its `force`, over a spatial hash grid ~~each system builds~~ each system builds - two since step 8d, one for forces and one for constraints (`300-Particle Constraints and Collision.md`) - every step (`compiler/src/particles/grid.rs`). Its review round reshaped the grid for speed and for 8d, which adds neighbour constraints on predicted positions. Timings are GPU pass time on an RTX 2060, whose steady GPU times vary by up to 4x between runs of one binary, so only A/B runs (`--ab`) were trusted.

## Alternatives considered

**The attributes neighbours read copied into cell order by the mark pass, the update writing in place, vs double buffering what `interact` reads and the update writes.** The first version read a neighbour's `position` and `velocity` through its slot (a random gather per candidate) and, since the update writes them, double-buffered them: every such attribute a fresh buffer per step. The mark pass already runs once per sorted index, so it also writes the attributes neighbours read in sorted order (Green's `reorderDataAndFindCellStart`); the traversal reads those copies, contiguous within a cell, and as they are copies the update writes every attribute in place - no double buffering at all, `BufferCopies` still 0.

**The cell table cleared each step, vs never cleared with each entry checked against the cell sorted at its start.** Never clearing saved a pass but cost the traversal a dependent random read per visited cell (and a binding). Clearing in the grid's first pass, with each cell's start and end side by side, measured faster in both A/B runs (GPU -12.5% and -6.6%).

**A table of the capacity's power of two (17 bits at 100k particles), vs rounded down to whole radix digits (16 bits).** The 16-bit table saves a radix pass, but more cells collide: steady GPU 23-35% slower in two clean A/B runs. The reason is recorded on `GRID_TABLE_BITS`.

**The cell size computed once per step into a buffer every grid pass and traversal reads, vs each kernel folding the largest radius itself.** Two spellings of one value that must agree: if they drift, the traversal looks in the wrong cells and silently misses neighbours. ~~One pass computes it;~~ The grid's first pass (`grid_start`) writes it, and for a touching reach the pass computing the largest extent alive may raise it (`300-Particle Constraints and Collision.md`); the radius is recorded as read by `interact`, so it binds like any input.

**A fixed population sorts by the cell alone; a pool by the cell then `element_id`, vs one key for both.** The traversal order inside a cell decides a floating-point sum, so it must be the same every run. A fixed population's slots are already in `element_id` order and the sort is stable; a pool's alive list is appended with atomics (step 6), so it also sorts by `element_id`, on all 32 bits since it is a running birth counter, never below the capacity. A stable compaction of the alive list would let a pool sort by the cell alone; it was raised with the user, not decided here.

**A test needing what the GPU lacks skipped by a `GpuFeatureMissing` marker on its error, never counted as passed, vs skipping on "running in CI".** The skip follows the GPU, so a CI runner with subgroups runs the tests. Only what no build change of ours fixes carries the marker: no subgroup operations, unusable subgroup sizes, too little workgroup memory; DX12 without DXC fails instead, since a build with `static-dxc` runs it.

**A fresh buffer never merged with another, vs callers chaining `like` inputs to keep two apart.** Two `DtnUninitializedBuffer`s of one shape keyed as one pure op, so their two writers shared a buffer; the grid sized each buffer "like" a different one to keep them apart. ~~`KeyKind::Unique` keys such an op by its index, at the op, so no caller needs to know.~~ `KeyKind::Fresh` keys such an op by its index and the steps its call ran, never by what it is `like`, and the store never keeps it, so no caller needs to know: chaining `like`'s key, one made like a buffer written only at birth was kept from step to step, and its writer copied it every step.

**`interact(p, other)`, vs the plan's `interact(self, other)`.** `self` is a reserved word in WGSL.
