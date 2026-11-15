# Mipmap Generation and LOD Bias

*2026 March 8*

*Partially superseded by [132-Texture Sampling and VVISF Parity.md](132-Texture%20Sampling%20and%20VVISF%20Parity.md): ISF sampling now reads mip 0 only and the bias argument is a deliberate no-op (matching VVISF, which never generates mipmaps), so the ISF-quality and bias rationales below no longer apply. The bias overloads remain for compilation compatibility, and mipmaps are still generated - today their consumers are the blit's minification path and the 3D renderer's `Trilinear` sampling.*

## Context

ISF shaders like `lidar.fs` use `texture2D(imageName, coord, bias)` with a third LOD bias parameter, which broke compilation because our generated GLSL helpers only accepted `(vec2 coord)`. Additionally, mipmaps improve sampling quality for any pass that minifies textures (e.g. `3d_rotate.fs`).

## Decisions

### Always generate mipmaps vs on-demand

**Considered:**
- Only generate mipmaps when a LOD bias parameter is detected in the shader
- Always generate mipmaps for all textures with mip levels

~~**Chosen: Always generate mipmaps.** The cost is small (~33% more VRAM, negligible GPU time (microseconds)), and mipmaps improve quality even without explicit bias (e.g. `3d_rotate.fs` was already identified as needing mipmaps). Detecting bias usage would add complexity for marginal savings.~~ *(Superseded by [240-Mipmaps Where Read.md](240-Mipmaps%20Where%20Read.md): measured, the regeneration was most of an animated ISF's per-frame allocations; a texture now gets a chain only where a shader samples it above level 0, made by an op.)*

### GLSL function overloads for bias (matching VVISFKit)

The reference ISF implementation (VVISFKit) uses `ISFGLMacro2D.txt` and `ISFGLMacro2DBias.txt` with separate function overloads for with/without bias. We match this: same function names, GLSL overload resolution picks the right variant.

The existing `TwoArg` expansion already captures everything after the first comma (including the bias), so no parser changes were needed - just matching GLSL overloads on the receiving end.

### MipmapGenerator as a shared resource on Runtime

**Considered:**
- Create a new `MipmapGenerator` in each function that needs it (e.g. `convert_cpu_image_to_gpu`)
- Store on `Runtime` and thread through as `&mut MipmapGenerator`

**Chosen: Shared resource.** Recreating it in leaf functions wastes the lazy pipeline cache. Lives on `Runtime`, passed through `ExecutionContext` and as a parameter to `as_gpu_texture()`.

### Convenience method on ExecutionContext

`generate_mipmaps(&mut self, texture)` on `ExecutionContext` solves the split borrow problem (needs both `encoder` and `mipmap_generator` from the same struct). Returns `Result<()>` - no panics.

### Mipmap safety contract: comment instead of typestate

~~Only 2 write paths need mipmap generation: `RtnRenderPass::render()` and `convert_cpu_image_to_gpu()`. Considered a typestate pattern (`DirtyTexture` -> `PooledTexture` via `generate_mipmaps()`) for compile-time enforcement. Chose a doc comment on `TextureSpec` instead - the surface area is small enough that runtime discipline is cheaper than the type-level machinery.~~ *(Moot since [240-Mipmaps Where Read.md](240-Mipmaps%20Where%20Read.md): nothing regenerates after a write any more - a written texture has a single level.)*
