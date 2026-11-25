# Empty Buffers

*2026 November 25*

A particle scene spawning from, or populated by, a Table with no row failed with "binding an empty buffer to a shader": WebGPU refuses a binding of size 0, so any pass bound to an empty column failed. The user wanted such a scene to work and show no particle (fcab5501, then 2ea43628).

## Alternatives considered

**An empty buffer bound over the room for one element, its length still 0, vs. a pass skipped whenever it sees an empty buffer.** Skipping (the user's question) would leave outputs unproduced: a render pass drawing no particle must still clear its image to transparent, and a pass can have real work while one of its buffers is empty (a full-screen shader looping over a Table of lights with no row, a kernel updating particles that also reads an empty Table's columns). Every buffer is allocated with at least `ELEMENT_ROOM_IN_BYTES` (a `vec4`, the widest element a storage array may hold, since arrays of structs and matrices are refused at reflection), and bound over one reflected element; a shader indexing it by a count of 0 never reads it.

**A pass the CPU knows runs nothing skipping its GPU work, and only then the refusal of an empty buffer whose `arrayLength` the shader reads, vs. refusing it at every bind.** Bound over one element, an empty buffer's `arrayLength` is 1, which a shader bounding itself by it would misread, so that binding is refused - but only by a pass that dispatches or draws: a compute pass dispatched by a known count of 0 skips its bind groups and its dispatch ~~(its outputs still passed on)~~ (its written inputs passed on as they arrived, never copied for a write that does not happen; a count on the GPU of a capacity of 0 runs nothing either), a render pass drawing nothing its bind groups and draw (its attachments still cleared). The common case, a kernel bounded by the empty buffer's own length, then runs nothing and binds nothing.

**Not yet: `arrayLength` rewritten into a length we pass.** We compile shaders through naga, so every `arrayLength(&x)` could read a length from a binding of our own, which can be 0, and no empty buffer would ever be refused. It costs a shader rewrite and a binding for every shader reading a length, for a case no shader hits today (the `TODO(Slots)` in `verify_no_misread_length`, which `create_bind_groups` calls).
