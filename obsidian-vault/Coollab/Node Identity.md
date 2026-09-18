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

- The [[Editor]] is now a live caller of the workaround, so the real scheme has something to migrate: each placed node gets a per-instance `DtnIsf::label` built from its `egui-noodle` node id, which is what keeps two copies of one ISF from colliding. Those ids are never recycled (`175-Node Graph Canvas.md`), so the label is stable for the node's lifetime - but nothing serializes it, so it does not survive a save/load, and two nodes the user happens to name alike still collide. Pins are already identified by a hash of their ISF `NAME` (`176-ISF Pin Identity.md`); user-renamable Graph Input pins will need a minted id under the same opaque `InputId`.

## Pin identity

The same question one level down, and it already has a consumer: a connection has to say *which pin* it targets.

- Connections name the pin by **name** today (`UiConnection.to_input`). An index was rejected outright: adding an input to a node definition shifts every wire after it onto the wrong pin, silently, which corrupts the user's graph rather than failing. See `173-Editor Graph Preview.md`.
- A name is stable against *inserting* a pin but not against *renaming* one. That costs nothing yet, because for an [[ISF]] the name **is** the identity - it is the GLSL uniform the shader reads, so renaming an input means editing the shader, and there is no rename operation in the UI to break under.
- It breaks when user-authored Graph Inputs land ([[Pure Node Inputs]]), where a pin is a label the user can rename freely. Then a connection needs a stable per-pin id, minted at authoring time and serialized - the same design as the node-level question above, and ideally the same scheme. Only `UiConnection.to_input` changes.
