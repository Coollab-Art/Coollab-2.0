Research for step 2 of the functions plan ([[ValueFunction]]), 2026-11-29: whether `naga_oil`, the `wesl` crate or Slang should take over our naga-IR composer. Decided and built in step 3b: `310-Module Imports.md` (composing in naga IR ourselves, WESL's top-of-file `import` read by our own reader, no `naga_oil`, no `wesl` crate, no Slang now). What stays open is Slang's autodiff.

## Slang for autodiff, ahead of time?

- What it would bring: generics checked at definition, `associatedtype`, overloads, link-time types (`extern struct S : IShape;`) - "pass a function to a node" maps onto a struct implementing an interface given as a generic or link-time type - and autodiff (forward through generics and interfaces, `min`/`max`/`smoothstep` built in, bounded loops), which is what exact SDF normals need.
- Its WGSL target is validated against Tint, not naga, and naga's SPIR-V front end has open control-flow bugs (#4449, #11163): a Slang path would need a test that every node's output passes naga.
- Browser: `slang-wasm` about 25 MB raw, about 8 MB brotli - acceptable for a browser editor only if worth the download. Errors map to Slang lines; mapping a later naga error back needs its source map plumbed through ours.
- Autodiff only reaches what Slang composes: with composition in naga IR, it differentiates one node at a time. It still works if each shipped node also ships Slang's forward derivative (`fwd_diff(main)`) and our composer chains them as it chains the `main`s - a node without one (a user's WGSL or GLSL) falling back to finite differences on its link. The alternative is a forward-mode pass of our own over naga IR (dual numbers per expression, a derivative per builtin), which covers user nodes and GLSL too and would sit beside the CPU interpreter, over the same IR.
- What autodiff buys for SDF normals is exactness, not speed: a 3D gradient in forward mode costs about what the tetrahedron technique's 4 evaluations cost; the gain is no epsilon to tune (artefacts on fine detail or far away). Footprints through warps (a warp's Jacobian) are the other reader.
- Revisit when exact gradients become the bottleneck (`gradient_of_<id>`, the 3D renderer's SDF normals): only autodiff, for our own shipped nodes, would justify a second language.

## Also from this research

- [[Infinite Field Language]] for the authoring conventions and computed properties of steps 3 and 4.
- `@if` (WESL's conditional code) waits for a user's Brick needing a different body per dimension - the dimension generic needed none (`317-Dimension Generic.md`): naga refuses unknown attributes, so it needs our naga fork to accept it.
- Type parameters as `alias T = vec3f;` per instance work with naga today, no WESL needed.
