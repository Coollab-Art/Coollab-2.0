[[Compiler]] [[Runtime]] [[3D Renderer]]

The original motivation (render-pass chains were non-cacheable end-to-end under the in-place mutation model) is resolved: every op caches under its key, and a pass writes an attachment in place only when it holds it alone, into a copy otherwise (`225-Ownership and In-Place Writes.md`). What remains open:

- Cheap-op knob: some ops are cheaper to recompute than to hash + cache (small scalar/arithmetic ops). Needs a per-op-type cost judgement and a mechanism (the old `cacheable: bool` was removed with the mutation model). Related to the register-machine / small-ops ideas in [[Roadmap Dev]].
- The general change-group idea (nodes expose *dependencies*, not just a flat key, so the compiler can find groups that change together and cache only at group boundaries) may still pay off for skipping version *hashing* inside groups, even now that chains cache - unclear if worth it?
- A more radical direction, worth weighing against everything above: expose caching itself as graph nodes. See [[Execution Model]].
