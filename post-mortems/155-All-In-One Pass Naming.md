# All-In-One Pass Naming

*2026 August 12*

*2026 August 21: the prefix is now kept only where a composite would collide with an atomic, which is just `DtnAllInOneComputePass`; the others are `DtnFullscreenPass` and `DtnMeshPass`. See `163-Self-Describing Geometry Buffers.md`.*

*Status: implemented.*

`144-Mesh Pass Naming.md` settled that a composite expanding into a render pass *plus* pipeline, layouts, bind groups and uniform buffers should still be called `*Pass`, because a render pass is its contract. Adding a compute equivalent broke that: the composite's natural name, `DtnComputePass`, is also the natural name for the new *atomic* mirroring `wgpu::ComputePass`, and on the render side those two names had been kept apart only by the accident that the composites are qualified (`Fullscreen`, `Mesh`) while the atomic is not. The user asked for one word meaning "I do it all, pipeline + pass" shared by all three, so the composites became `DtnAllInOneFullscreenPass`, `DtnAllInOneMeshPass` and `DtnAllInOneComputePass`, and the atomics kept `DtnRenderPass` / `DtnRenderPipeline` and gained `DtnComputePass` / `DtnComputePipeline`. The user's own verdict: *"I'm not 100% convinced but it will do for now"* - so this is settled provisionally, and a future rename should read `144` first.

## Alternatives considered

**Keeping `*Pass` on the composites and renaming the *atomics* to `DtnDraw` / `DtnDispatch`.** The recommended option, and the one to expect a future agent to re-propose, because it costs no rename of the two existing composites and gives the atomics arguably better names: each encodes exactly one draw or one dispatch inside a pass, so `DtnDraw` states the one-draw-per-pass constraint that `DtnRenderPass` hides. It is also forward-compatible with the multi-draw split sketched in `[[Execution Model]]`, where `DtnDraw` is precisely the node that would survive. Rejected by the user in favour of a prefix shared across the composites; the argument against it is `144`'s own - `DtnRenderPass`'s 1:1 mirror of `wgpu::RenderPass` is worth more than the disambiguation, and moving the churn onto the atomic spends that.

**`DtnProgram*` and `DtnShader*` prefixes.** `Program` in GL's linked-stages sense is the closest existing word for "everything needed to run", and reads fine in suffix or prefix position. `Shader` names what you hand the node, which is how a caller thinks about it, but names the ingredient rather than the contract, and `DtnShaderMesh` / `DtnShaderCompute` sit one word away from the real hardware stages "mesh shader" and "compute shader". Both were rejected in favour of `AllInOne`, which is blunter but says the actual property - it assembles the whole thing - without borrowing a term that already means something else in graphics.

**Why the prefix goes on the composites rather than the atomics.** The composites are the layer a caller touches and the layer whose membership grows (a fourth `AllInOne*` is plausible); the atomics are a fixed mirror of the wgpu object set, and their names are load-bearing for anyone arriving from wgpu docs. Prefixing the composites also keeps them adjacent in an alphabetical file listing, which is the practical reason `gpu_helpers/` now reads as three siblings followed by the attachment helpers.

**Sweeping the post-mortems, versus leaving their prose intact.** Same call as `144` made: `post-mortems/` keeps `DtnFullscreenPass` / `DtnMeshPass` in its dated text, and `144` gained a note under its date pointing here. Living docs (`AGENTS.md`, `guidelines/`, the Obsidian vault) were updated. The cost is the same one `144` recorded - a grep for the new name does not reach the history.
