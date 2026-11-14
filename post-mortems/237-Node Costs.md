# Node Costs

*2026 November 14*

The op profiler measured every op of the preview, but nothing said which node of the user's graph they belonged to, nor showed it. Now `PullProfile::cost_by_node` sums each node's ops, the editor profiles its preview every frame, the `runtime.module` debug window lists the last frame's ops with their recent times, the `graph.show_performance` toggle badges each node with its typical time and its share of the display's frame, and `profiler.read_op_profile` answers both. Stage F of the profiling plan; `guidelines/profiling.md` says how to use them.

## Alternatives considered

**Attribution through the call path, vs a provenance side table from codegen.** The plan had codegen emit, per function, a table from each op to the authored node it came from, carried through expansion. But every node of the editor's graph is a scene placed by a `DtnCall` stamped with its node (`ui_graph.rs`), and every op its scene runs has that call on its path (`CallSite::Authored`). So a sample's node is its path's outermost placed call, or the call op itself in the entry: no side table, no change to expansion. What stays unattributed is the plumbing between nodes - the black images and the variables filling unwired inputs - which no user placed. The side table becomes worth building when a node of the graph is expanded inline rather than called; until then it would be machinery for a case that does not exist.

**A node's time: its GPU time, else its CPU time, vs both.** What limits a frame is the slower of the two, but a node's CPU time is the time to record its passes, mostly negligible next to running them. The badge shows the GPU time where the device has timestamps, the CPU time where it has none, so the number means "what this node costs the frame" without a second figure to weigh.

**Every frame counted, vs the latest one.** GPU times come back a frame or two late, and a static graph's frames run nothing. Counting only the latest timed frame missed the frames that did run; every frame whose times came back since the last count goes in, in order. A pull that opened no pass gets a GPU time of zero at once (`GpuTiming`'s passless pulls): it would otherwise wait for times that never come, and hold back every later frame.

**Badges behind a debug option, for now.** The plan's badges are user-facing, but the editor has no Perform mode yet to turn profiling off in, nor a view menu to put the toggle in. `graph.show_performance` is a debug option, in the Debug menu and the palette: profiling itself is always on (its cost was within noise, `233-Op Profiler.md`), and the badge's wording - "4.0 ms · 25%", a mark and a hover for an irregular node - is already the user's.
