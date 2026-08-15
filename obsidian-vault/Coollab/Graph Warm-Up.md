Running a graph once at set-time so the first *real* frame doesn't stall on work that could have happened earlier. `Operation::preload` used to do a weak version of this and was deleted (`148-Load Image Split.md`) - it walked the same topological order as the executor but couldn't resolve an upstream op's output, couldn't compute a `version()` (no render size), couldn't touch GPU state, and had nowhere to put its result but a private field on each op. Every fix for those gaps was another step towards re-implementing `execute`, so the replacement is to just run `execute`.

Until this lands, the first frame after `set_rt_function` - and the first frame after a [[Switcher]] scene change, since only the active subgraph executes - does the file read, the image decode and the texture upload inline.

- **One real `execute` with side effects suppressed**, at graph-set time, over the whole tree including gated subgraphs (a scene nobody has selected yet is exactly what needs warming).
	- Seeds `op_caches` with genuine versions for free, so nothing needs a private cache and a stale warm-up can't be mistaken for a current output - frame 1 recomputes `version()` and re-executes on a mismatch.
	- Warms *pipeline compilation* too, which preload could never reach. That was `60-Lock Contention and Image Preloading.md`'s other named freeze cause ("adding scenes with slow-to-compile shaders") and is probably the bigger win.
- Which side effects have to be suppressed, and how? `OpFrameHistoryWrite` would push a bogus entry into its ring; `OpSwitcher::on_before_frame` mutates variables. Is the list closed, or does every stateful op need an opt-out? A `warm_up: bool` on the context, versus a `fn has_side_effects()` classification, versus running with `on_before_frame` skipped entirely?
	- Careful with `OpVideoPlayer` and `OpAudioInput` - "execute once early" may mean decoding a frame or opening a device at a surprising time.
- Where does the render size come from at graph-set time? The app knows its preview size; a mismatch on frame 1 is self-correcting (the version changes, the op re-executes), so this may be a non-issue - but it means the warm-up can waste work when the size is wrong.
- Errors: a warm-up run can legitimately fail (a variable not yet on the blackboard, a missing file). Swallow like preload did, or surface? Swallowing hides real failures until frame 1 reports them anyway; surfacing may reject a graph that would have worked.
- Should it run off the render thread? The whole point is to not block, and today `set_rt_function` is already the slow call the lock ordering is designed around (see `60-Lock Contention and Image Preloading.md`).
- Interacts with [[Incremental compilation]]: once warm output caches survive a recompile, most of a warm-up is already done and this only has to run for genuinely new nodes.

Related: [[Runtime]], [[Live Coding]], [[Feedback]].
