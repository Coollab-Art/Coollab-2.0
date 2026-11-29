A [[Compiler]] pass that merges adjacent ops of a unit's `DataFunction` into one, so the IR stays made of small explicit ops (each conversion visible, cached and profiled on its own) while the runtime runs fewer of them. See [[IrGraph and OpList]].

- Start with CPU ops: a value conversion feeding a uniform write. A uniform field taking a date or an enum its `vec4` or `int` stores gets an `OpConvert` before its `OpUniformBuffer` (`convert_uniform_fields`), one more op to key, cache and schedule per field, for a cast the write could do while it packs the bytes.
	- Fuse only when the conversion has no other reader: one feeding two uniform buffers stays shared.
	- What the fused op keys on: the convert's key folded into the write's, so a cache hit stays exactly as precise as before?
	- The fused op must keep what the convert does on an edge (an enum off its list becomes `OFF_LIST_ENUM_INT`) and its errors: the convert's own code called from the write, rather than a copy of it?
- Generic, not one hand-written pair at a time: a fusion is a rule "op A whose only reader is op B becomes B reading A's inputs", each op kind saying which of its inputs can absorb which producer kind. Where does that table live - on the op (`OpTraits`) or in the pass?
- Later candidates, once the CPU case shows the shape:
	- Chains of pure value ops (math on a variable, then a conversion) into one evaluation.
	- An image conversion (`OpConvertImage`) whose only reader is a pass sampling it: decode in that pass's shader instead of a blit of its own. Needs the pass's shader to be generated with the decode, so it is a codegen change, not just an op merge.
- Profiling: a fused op shows as one in [[Benchmarking]] and the op profiler, so the pass needs a debug option to turn it off and compare?
- => NO to fusing at graph-build time (each HirNode converting what it reads itself): that is the implicit conversion `120-Convert Redesign.md` and `254-Encodings as Contracts.md` ruled out. Fusion runs after the conversions are explicit, as an optimization the IR does not see.
