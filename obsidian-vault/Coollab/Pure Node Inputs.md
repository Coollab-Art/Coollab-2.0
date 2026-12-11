Open follow-ups from `84-Pure Node Inputs.md`. The foundation shipped, then the runtime model was reworked in `85-IrGraph and OpList.md` (typed pins, `RtFunction`), which superseded most of the original cleanup list. What still stands:

## Plan 2 territory ([[IrGraph and OpList]])

- Cross-subgraph CSE - a lowering pass that detects identical sub-chains across the graph (same op + same inputs + same params) and consolidates them. Standard SSA optimization. Plan 2 compiler pass.
- Exposed-parameter signature model (main signature vs auxiliary params) and explicit-conversion-between-signature-types: see [[IrGraph and OpList]] design notes.

See [[IrGraph and OpList]] for the surrounding design: authoring IR with everything-as-a-node, lowering passes producing the optimized form for [[Coollab Player]] and [[Perform Mode]] jumbo builds.

## Follow-ups after `98-Pure Operations and Derived Versioning.md`

Operations are now pure functions of their pins (ambient state only in leaf sources), and a pure op's `version()` derives from its inputs. Enabled but not built:

- Split I/O from transformation for `VideoPlayer`, the way `LoadImage` was split into `HirLoadFile` -> `HirDecodeImage` (`148-Load Image Split.md`). `OpVideoPlayer` takes its path as a pin but opens the file itself, in its job; a video is too big to load whole as `OpLoadFile` does, so the split would hand over an opened file rather than its bytes?
- Constant-folding: a lowering pass that evaluates a pure op whose inputs are all constants and replaces it with a `Constant` source. Pairs with the cross-subgraph CSE above.
- Intra-frame memoization of resolved-on-reference values => NO for now: only helps a pure node that is expensive *and* multi-referenced *and* fed by a volatile input, and in that case a cached `Operation` is the better answer. Revisit only if a cheap-to-make-but-not-trivial pure source appears with many consumers.
