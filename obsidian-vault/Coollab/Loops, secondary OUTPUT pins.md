 ![[Pasted image 20251106193421.png]]

Loops wrap a sub-graph which receives info on the left (index, center of cell, etc.)
![[Pasted image 20251106193811.png]]
(And output either with a "Main node" toggle (but might be confusing with the real toggle outside). Or instead they just plug to an out pin on the right edge of the subgraph)

![[Pasted image 20251106220327.png]]

![[Pasted image 20251106220541.png]]
(Or join Image and Depth into a "3D Image" struct? (But then we need to compute both all the time))

![[Pasted image 20251106220727.png]]
Blends the two images using depth information to proper handle who is on top of who

Maybe the pins are a struct that contain several functions (instead of several data). So we can only eval the ones we are interested in, but still pass multiple at once (et Image & Depth, Shape 3D & Material) ([[Multi main functions]])

Just like Color -> Color implicitly handles alpha, Shape3D -> Shape3D would implicitly handle Material, and some nodes (like Join Shape 3D) would explicitly implement the Material function.

Check out Blender's Repeat and Simulation zones

When creating a feedback "node" it would create both IN and OUT nodes for feedback group 1. If we create another feedback it will be group 2, etc. We can duplicate IN nodes to have two refs to the IN of the same group, but we cannot duplicate OUT. Each group could have it's own color to make t distinct from the others.

Also need to be able to choose the number of frames of delay of a group, and have INs for each of those frames.

![[Pasted image 20251106222335.png]]
This version is more generic, but maybe harder to manipulate / easier to misuse it? Do we need that genericity? I like the big Feedback group below

![[Pasted image 20251106221714.png]]

## Point Set

Good use case for point set: [TD Collage tutorial](https://youtu.be/jDYtJ1HyJ8U?list=PLETIOvKqXroeKFeVh6aJnnItUI_Fh5u1N)

## Plan: explicit output IrNodes + leaf lint (follow-up)

- Replace `IrnGraph.outputs` (named `OutputPinAddress`es) with explicit output `IrNode`(s) (e.g. `IrnOutput(image)` sinks). Makes outputs ordinary force-resolved leaves and naturally allows several outputs (the Image + Depth / "3D Image" case above). Touches `lower`, subgraph inlining (`GraphInput`/output wiring), [[Switcher]] scenes, PerChannel inner (each sets a single `output` today). See [[IrGraph and OpList]].
- Leaf lint: warn when a leaf (nothing consumes it) is neither an output node nor a side-effecting sink (`IrnRecordFrame`, future OSC senders) - it executes but does nothing, a graph-author bug. Needs an explicit "has side effect" classification on operations (we have OpKind::Cpu/Gpu but not side-effect-ness).
- Editor side: the feedback-group UX above (one IN + one OUT node per group, per-group color, N frames of delay with an IN per frame) compiles to the [[Feedback]] Sample/Record nodes - IN = Sample(group, k), OUT = Record(group). The "cannot duplicate OUT" rule above matches "one writer per buffer".
- Verification: lowering tests for a multi-output graph; lint unit tests (side-effect-free dangling leaf warns; output nodes + sinks don't).

### Concrete driver: `IrnFrameHistoryWrite` wants 0 outputs (now implemented as a passthrough workaround)

The shipped [[Feedback]] `IrnFrameHistoryWrite` is a pure side-effecting sink - it records its input into the ring and produces nothing. But the IR currently forces every node to have exactly one output (`add_node` returns one `OutputPin<T>`, `output_pins()` returns one pin), so it passes its input image straight through as a dummy output. That tap is unused: consumers read the producer directly (the ISF path does), and force-resolve-all-operations runs the sink regardless - it exists *only* to satisfy the one-output rule. This is the first real motivation for the 0-or-many-outputs work:
	- 0 outputs: `IrnFrameHistoryWrite` (and future OSC/NDI/save-to-disk senders) become true sinks - no dummy passthrough, no unconnectable handle from `add_node`. Pairs with the leaf lint's "side-effecting sink" classification above.
	- Doing it cleanly needs `add_node` to stop assuming exactly one typed output: a node declares 0..N outputs, and `add_node` returns a handle shaped to match (nothing / one / a tuple). Until then the passthrough stays - documented as awkward in `irn_frame_history_write.rs`.

### Status (2026 June 29): 0-output sinks shipped

The 0-output piece is done - see `104-Zero-Output IrNodes.md`. An IrNode may now have 0 outputs: the old `IntoIrNode` trait split into `SingleOutputNode` (feeds `add_node -> OutputPin<T>`) and a new `SinkNode` (feeds `IrGraph::add_sink_node`, returns no handle). `IrnFrameHistoryWrite` is a true output-less sink now (`output_pins() -> vec![]`, no passthrough). The graph still keeps exactly one output (`IrGraph.output`) - multi-output graph outputs were *not* done.

Still deferred from the plan above:
- Multiple graph outputs / `IrnOutput` replacing `IrGraph.output`. Open: output identity is ordered `Vec<OutputPinRef>` (primary = index 0; minimal but positional) vs named slots (`OutputSlot` enum Color/Depth; order-independent, editor-friendly, more machinery)? Deferred until secondary-output *consumption* (depth compositing, the "3D Image" struct above) has a real consumer.
- Leaf lint: warn on a dangling leaf that is neither a graph output nor a side-effecting sink (needs an Output/Sink/Pure role classification as an exhaustive `match` over `IrNode`). Cleaner once `IrnOutput` exists.
- Editor [[Feedback]]-group UX: one OUT (`IrnFrameHistoryWrite`) + N IN (`IrnFrameHistoryRead`) per group, per-group color, "cannot duplicate OUT".

### Status (2026 August 4): multi-output shape settled, typed multi-output still open

`135-Dtn Nodes and Compiler Phases.md` replaced `NodeHandle` with `OutputPins`, a *named producer set* - so the "ordered Vec (positional) vs named slots" question above resolved in favour of **named**, and a graph or node may now expose several outputs (`output_pin()` / `output_pin_named(name)`, no implicit coercion). Graph outputs are named, so `IrnOutput`-as-a-node was not needed for that.

Still open, and deliberately not built:
- **A statically-typed multi-output node.** A node's `TypedDataNode::Outputs` is an associated type, so a node with a *fixed* output set could declare a struct (`struct TextMesherOutputs { vertices: OutputPin<DtyVertexBuffer>, indices: OutputPin<DtyIndexBuffer> }`) and get `outputs.vertices` compile-checked, instead of `output_pin_named("vertices")?.try_typed()?`. The planned `DtnTextMesher` (exactly 1 VertexBuffer + 1 IndexBuffer, see [[Text]]) is the first real driver. The design was sketched and skipped because every current multi-output node has a *build-time-variable* output set (a render pass: one image per attachment added), where a struct cannot express it:
	- `trait StaticOutputs: ErasedOutputs { fn descriptors() -> Vec<OutputPinSpec>; }` - an *associated fn*, since `output_pins()` must answer before expansion when no `Outputs` value exists. Then `output_pin_specs()` becomes `<Self::Outputs as StaticOutputs>::descriptors()`, generated by the same macro invocation that declares the struct, which makes "one producer per declared output" **structurally** unbreakable instead of a `debug_assert!`.
	- Extend `impl_ir_node!` with a multi-output form so the struct and the descriptors come from one declaration, keeping data types declared once in the node's own file.
	- Until then the `debug_assert!` name-set check stays, and a fixed-output-set node uses `OutputPins` like a variable one.
- The **leaf lint** (warn on a dangling leaf that is neither an output nor a side-effecting sink) is still not built.
