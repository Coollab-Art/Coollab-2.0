# GPU Radix Sort

*2026 November 25*

Step 8 of the particle plan builds a neighbour grid every substep, sorting the particles by (cell, `element_id`) so the order inside a cell, which decides a floating-point sum, is the same on every run. Step 8b built the sort as a general primitive (`OpSortByKeys`, `DtnSortByKeys`, ~~`runtime/src/buffer_data/sort_by_keys.rs`~~ `runtime/src/buffer_data/sort_by_keys/`), and its review round reshaped it for the grid's use. Timings below are GPU pass time on an RTX 2060 (Vulkan), full 32-bit keys.

## Alternatives considered

**A stable LSD radix sort, vs an atomic counting sort.** Decided with the plan: a counting sort takes about half the passes but is not stable, so neighbour systems would differ from run to run at one frame rate and their snapshots would flake; renderers sorting later (step 11) would still need a sort.

**Ranking keys within a workgroup through subgroup operations, vs through workgroup memory alone (decided by the user).** The project is desktop-first, and a subgroup ranks its keys with a few ballots; an adapter without subgroups is a user error naming it, with no fallback. Kernels run with workgroups of 256 on NVIDIA and a layout sized from the adapter's subgroup sizes (WARP's 4 to 128 lanes give 128 threads and 32 subgroup slots).

**Ballots matching the same digit within a round, the rounds ordered by a `workgroupBarrier`, vs relying on lockstep execution, vs ballots across rounds with no atomic.** The first version read the prior value of an atomic add another lane made in the previous round, which holds on lockstep hardware but not by WGSL's memory model (subgroup operations do not synchronize, the atomics are relaxed). A barrier per round costs nothing measurable (0.36 ms at 100k, as before); matching digits across rounds with ballots and no atomic made the sort about twice as slow (0.61 ms at 100k, 3.5 ms at 1M).

**8-bit digits, vs 4-bit.** 4-bit digits were slower at every length (0.42 ms against 0.36 ms at 100k): twice the passes outweigh the smaller histograms.

**4 keys per invocation, vs 2, 8 or 16.** At 100k: 0.36 ms with 2 or 4, 0.38 with 8, 0.46 with 16 (too few workgroups); at 1M: 2.14 ms with 2, 1.79 with 4, 1.76 with 8, 2.80 with 16. 4 is the fastest at 100k and within noise of 8 at 1M.

**Per-tile histograms in workgroup atomics, vs aggregated per subgroup through ballots, vs one upfront histogram per word.** A cell word's high digits are mostly zero, which seemed to serialise the shared atomics; on NVIDIA they beat the ballots even on low-entropy keys (2.01 ms against 1.73 at 1M). Counting every pass's totals in one upfront kernel per word saved the per-pass clears but was slower overall (1.76 ms against 1.67 at 1M).

**One compute pass per sort with its bind groups built once, vs a pass and a bind group per dispatch.** A two-word sort opened 24 compute passes and built 24 bind groups, each in its own error scopes, every substep, where 7 distinct ones serve them all: its fixed cost fell from about 0.22 to 0.14 ms at 1k keys (0.34 to 0.28 ms at 100k), and the CPU work with it.

**Below 33 tiles, the scatter summing its tile offsets itself, vs a scan dispatch.** It skips a dispatch per pass: 87 µs against 140 at 1k keys, 170 against 186 at 32k, but worse from 64k (248 against 235), so the threshold is 32 tiles.

**Not Onesweep.** A chained scan with decoupled look-back takes one kernel per pass, about 60% fewer dispatches, but relies on workgroups making forward progress, which WebGPU does not guarantee: it hangs on Apple and some ARM and Intel GPUs.

**No early return in the kernels, an indirect dispatch for a GPU count, vs a direct dispatch over the capacity with workgroups past the count returning.** An early return in the kernels doubled a full 1M sort (3.6 ms against 1.7) even when no workgroup took it. The direct dispatch was barely faster for a count far below its capacity (191 against 207 µs at 10k of 1M) and would need that early return.

**Not folding the next pass's tile histogram into this pass's scatter.** The per-pass histogram is at most 8% of a sort (4-6 µs per pass up to 100k, about 34 µs at 1M); the fold adds a global atomic per key and a clear per pass, so it cannot win clearly.

**A key word declaring the bits it uses (~~`KeyBits::BelowCapacity`~~ `KeyBits`) and whether it is output (`KeyWordOutput`), vs every word sorted on its 32 bits and output.** The grid's cell is a hash below the table size, a fraction of 32 bits, and the grid never reads sorted `element_id`s, so skipping the passes over unused bits and dropping a word from the scatter once consumed removes most of its fixed cost. ~~The bits are a run-time fact (a pool's capacity grows), read from the word's buffer capacity, not a compile-time constant.~~ The grid's table has a fixed length since step 8c, so it sorts by a fixed number of low bits, `KeyBits::Low(GRID_TABLE_BITS)` (`298-Particle Neighbors.md`); `KeyBits::BelowCapacity` stays for a key indexing its own buffer, whose bits are a run-time fact read from the buffer's capacity. Results are returned in whichever buffers the passes leave them, so a pass count that varies costs no copy back.
