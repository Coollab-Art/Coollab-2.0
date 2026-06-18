Open follow-ups from `84-Pure Node Inputs.md`. The foundation shipped, then the runtime model was reworked in `85-IrGraph and OpList.md` (typed pins, `OpSequence`), which superseded most of the original cleanup list. What still stands:

## Plan 2 territory ([[IrGraph and OpList]])

- `PerChannel`'s inner is still a single `Box<dyn Operation>`. Could evolve to own an inner `OpSequence` with a `GraphInput { slot: 0 }` node + arbitrary processing. Buys "PerChannel of a pipeline" (multi-stage per-channel processing) for free. Defer until a concrete use case asks for it.
- Cross-subgraph CSE — a lowering pass that detects identical sub-chains across the graph (same op + same inputs + same params) and consolidates them. Standard SSA optimization. Plan 2 compiler pass.
- Exposed-parameter signature model (main signature vs auxiliary params) and explicit-conversion-between-signature-types: see [[IrGraph and OpList]] design notes.

See [[IrGraph and OpList]] for the surrounding design: authoring IR with everything-as-a-node, lowering passes producing the optimized form for [[Coollab Player]] and [[Perform Mode]] jumbo builds.

## Follow-ups after `98-Pure Operations and Derived Versioning.md`

Operations are now pure functions of their pins (ambient state only in leaf sources), and a pure op's `version()` derives from its inputs. Enabled but not built:

- Split I/O from transformation: `ReadFileContent` (impure -> bytes) -> `DecodeImage` (pure bytes -> Image), so `LoadImage`'s residual filesystem impurity is isolated and the decode becomes pure/cacheable. Needs `lower` to support one IR node -> N operations (today only subgraph inlining is multi-op). Same shape would help `VideoPlayer`.
- Constant-folding: a lowering pass that evaluates a pure op whose inputs are all constants and replaces it with a `Constant` source. Pairs with the cross-subgraph CSE above.
- Intra-frame memoization of resolved-on-reference values => NO for now: only helps a pure node that is expensive *and* multi-referenced *and* fed by a volatile input, and in that case a cached `Operation` is the better answer. Revisit only if a cheap-to-make-but-not-trivial pure source appears with many consumers.
