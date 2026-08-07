How we name a node stably enough that things keyed on it survive a recompile and a save/load round-trip. Currently unsolved, and **a blocker before any public release** - shipping it wrong means users have projects on disk built on ids we then have to change.

- Two id families now derive from the same scheme, and both inherit the same weakness (`138-Variable Declarations on Nodes.md`):
	- `VariableId::stable(display_name, scope, name)` - `scope` is the node's label, so two nodes with the same label (two [[Layer]]s using the same ISF file) collide. `Blackboard::register` debug_asserts. Tagged `TODO(Variables)` in `plug_inputs.rs`.
	- `FrameHistoryId::stable(scope, name)` - same FNV-1a over (scope, name). A collision here is **worse**: two [[Feedback]] loops silently share one ring buffer, so it corrupts rendering rather than tripping an assert.
- Putting both on one scheme was deliberate, so one identity design fixes them together instead of one at a time. Codegen now rejects a duplicate declaration *within* one compilation unit, which catches a subset; across units it still reaches the [[Blackboard]].
- What a real scheme has to satisfy:
	- Stable across a recompile - [[Incremental compilation]] wants to key cached `RtFunctionDesc`s and warm runtime state (ring buffers, texture pools) on node identity, and `OpIndex` is positional so it can't serve.
	- Stable across a save/load round-trip, and ideally across *reordering* siblings - which rules out an index-in-parent path segment.
	- Derivable during expansion. The obvious shape is a path (`root/layer2/blur/radius`), but `expand_into(self, &mut IrGraph)` has nowhere to carry ancestry, and `ir::compile` starts a fresh graph per gated unit so a scope would have to be threaded across unit boundaries too.
- Candidate directions, none chosen: a uuid minted per node at authoring time and serialized with the project; a path built from user-authored names with a uniquing suffix on collision (breaks stability when the user renames); a content hash of the node's config (breaks when two identical nodes are legitimately distinct).
