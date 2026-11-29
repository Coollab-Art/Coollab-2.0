Geometry an operation generates each frame, rather than data baked into the graph - procedural meshes, terrain, particles, audio-reactive shapes.

`HirMeshPass::add_vertex_buffer` is the entry point: geometry arrives through pins, and each buffer carries its own element count so the pass draws everything it holds without being told a range (see `163-Self-Describing Geometry Buffers.md`). [[Text]] rendering is its only caller so far, which is what keeps it honest - the gaps below are the ones text does not exercise.

- Per-frame **instance** buffers. The count fallback handles them, but nothing produces one yet, so the path is unexercised.
- A [[Compute Shader]] pass writing the vertex buffer a render pass then draws. This is the one that makes real GPU-side generation possible - today the geometry op is CPU-side and uploads.
- A vertex stage generating from `@builtin(vertex_index)` alone - bufferless without being fullscreen. Still inexpressible, and there is a `TODO(Compiler)` in `verify_vertex_buffers` for it. It has no count source at all, so it needs `vertex_end` connected.
