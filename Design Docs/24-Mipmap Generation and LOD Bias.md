# Mipmap Generation and LOD Bias Support

*2026-03-08*

## Context

ISF shaders like `lidar.fs` use `texture2D(imageName, coord, bias)` with a third LOD bias parameter, which broke compilation because our generated GLSL helpers only accepted `(vec2 coord)`. Additionally, mipmaps improve sampling quality for any pass that minifies textures (e.g. `3d_rotate.fs`).

## Decisions

### Always generate mipmaps vs on-demand

**Considered:**
- Only generate mipmaps when a LOD bias parameter is detected in the shader
- Always generate mipmaps for all textures with mip levels

**Chosen: Always generate mipmaps.** The cost is small (~33% more VRAM, negligible GPU time (microseconds)), and mipmaps improve quality even without explicit bias (e.g. `3d_rotate.fs` was already identified as needing mipmaps). Detecting bias usage would add complexity for marginal savings.

### GLSL function overloads for bias (matching VVISFKit)

The reference ISF implementation (VVISFKit) uses `ISFGLMacro2D.txt` and `ISFGLMacro2DBias.txt` with separate function overloads for with/without bias. We match this: same function names, GLSL overload resolution picks the right variant.

The existing `TwoArg` expansion already captures everything after the first comma (including the bias), so no parser changes were needed — just matching GLSL overloads on the receiving end.

### MipmapGenerator as a shared resource on Runtime

**Considered:**
- Create a new `MipmapGenerator` in each function that needs it (e.g. `convert_cpu_image_to_gpu`)
- Store on `Runtime` and thread through as `&mut MipmapGenerator`

**Chosen: Shared resource.** Recreating it in leaf functions wastes the lazy pipeline cache. Lives on `Runtime`, passed through `ExecutionContext` and as a parameter to `as_gpu_texture()`.

### Mipmap safety contract: comment + TODO for typestate

Only 2 write paths need mipmap generation: `RtnRenderPass::render()` and `convert_cpu_image_to_gpu()`. Rather than a compile-time enforcement now, we added:
- A doc comment on `TextureSpec` explaining the contract
- A TODO suggesting a typestate pattern (`DirtyTexture` -> `PooledTexture` via `generate_mipmaps()`) for future compile-time safety

### Convenience method on ExecutionContext

`generate_mipmaps(&mut self, texture)` on `ExecutionContext` solves the split borrow problem (needs both `encoder` and `mipmap_generator` from the same struct). Returns `Result<()>` — no panics.

## Notes for Later

- The typestate pattern for mipmap safety (TODO in `texture_pool.rs`) could be implemented if we find bugs from forgotten mipmap generation
- Sampler configuration (address mode, filter mode) is still hardcoded — marked with existing TODO in `bind_group.rs`
