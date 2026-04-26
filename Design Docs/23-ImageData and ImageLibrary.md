# ImageData ColorSpace and GPU Cache

*2026-03-07*

## Context

The trigger was a ping-pong texture bug with the `video_snake.fs` ISF shader: `RtnTransparent` created a dummy 1x1 texture on the fly for unallocated PingPongRead sources, but nothing kept the `PooledTexture` handle alive. After `make_bind_group` returned, `Arc::strong_count` dropped to 1 (only the pool held it), so the pool immediately reused it as a ping-pong write target — causing the same GPU texture to be used as both `RESOURCE` and `COLOR_TARGET` in the same pass (wgpu validation error).

The initial idea was to return `Vec<PooledTexture>` from `make_bind_group` to keep handles alive. This was rejected in favor of a broader refactor: store persistent placeholder textures in `ImageLibrary` (which holds a reference, keeping `strong_count >= 2`).

Other improvements addressed in the same refactoring:
- No way to distinguish sRGB vs LinearRGB color spaces (hardcoded to `Rgba8UnormSrgb`)
- `ImageLibrary` only stored `CpuImage`, so every node that needed the same image on the GPU would independently upload it. We wanted to share GPU textures too.

## Decisions

### ImageLibrary stores ImageData instead of CpuImage

Previously `ImageLibrary` stored `CpuImage` and callers converted to GPU independently. Now it stores full `ImageData`, so clones share the GPU cache via `Arc<Mutex<Vec<PooledTexture>>>`.

**Eager vs lazy GPU conversion:** Initially proposed eager conversion in `get()` (pro: simple sharing; con: `get()` needs wgpu + pool params). Chosen: lazy conversion in `as_gpu_texture()`, with interior mutability so the cache is shared across clones.

**Interior mutability (Arc+Mutex) vs &mut self:** We chose interior mutability because:
- Multiple nodes may hold clones of the same `ImageData` from different parts of the graph — requiring `&mut` would mean only one could convert to GPU
- The cache is append-only (we never remove from it), so concurrent access is safe and contention is minimal
- It matches the existing `PooledTexture` pattern (Arc-based sharing)

**DataOwnership for library images:** Considered `MightChange` (since hot-reload would change the image). Kept `WontChange`: hot-reload creates a *new* `ImageData` with a bumped version, it doesn't mutate the existing instance. `MightChange` is for things like ping-pong textures where the same GPU texture gets overwritten next frame.

### ColorSpace enum on ImageData

The generic `ImageData` previously always assumed sRGB. But render passes output linear, and future Python scripts might output linear too.

Added `ColorSpace` (Srgb/LinearRgb) to `ImageData`, passed to constructors. Each color space maps to a default texture format: Srgb -> `Rgba8UnormSrgb`, LinearRgb -> `Rgba8Unorm`.

**Alternatives not chosen:**
- Inspecting image ICC profiles (too complex, `image` crate doesn't support it)
- Hardcoding `Rgba8UnormSrgb` everywhere (breaks for render pass outputs and future script outputs)
- Full color management system with ICC profiles (deferred to the future)

### Two separate GPU conversion methods

Originally callers had to specify a format even when they didn't care. Evolved through several iterations:

Result:
- `as_gpu_texture()` — format-agnostic, returns any cached texture or converts using color_space's default format
- `as_gpu_texture_with_format(format)` — exact format match

Bind groups that don't care about format (including PingPongRead) use `as_gpu_texture()` — their layouts use `Float { filterable: true }` which accepts any filterable float format.

### GPU cache as Vec instead of HashMap

Evolution: `Option<PooledTexture>` -> `Option<(TextureFormat, PooledTexture)>` -> `HashMap<TextureFormat, PooledTexture>` -> `Vec<PooledTexture>`.

The HashMap was overkill — in practice there are rarely more than 1-2 cached formats per image. Linear scan over a Vec is faster than hashing. The switch to Vec was also enabled by realizing that `PooledTexture` derefs to `wgpu::Texture` which has `.format()`, so the format doesn't need to be stored separately. This also removed the explicit `format` parameter from `from_gpu()`.

### Private cpu field

Made `cpu` private to enforce that all access goes through the public API. This ensures GPU cache consistency and prevents external code from modifying the CPU data without invalidating the cache.

### ref_count() for eviction

`ImageData::ref_count()` counts via the `gpu_cache` Arc since it's always present (non-optional) and all Arcs in ImageData are cloned together, so their counts stay in sync. Only one Arc needs checking.

### FlatColor replaces RtnTransparent

Evolution: `RtnTransparent` (RuntimeNode) -> `Texture2dSourceDesc::Transparent` + `Texture2dSourceDesc::Dummy` -> `Texture2dSourceDesc::FlatColor { r, g, b, a }` (generic).

`RtnTransparent` was a full RuntimeNode that existed only to produce a 1x1 texture. Replacing it with a descriptor-level `FlatColor` variant resolved at runtime via `ImageLibrary::get_flat_color()` keeps a persistent reference (pool ref_count >= 2), preventing the original texture reclamation bug.

Placeholder color is magenta (1, 0, 1, 1) to make uninitialized buffer reads visually obvious. Also simplified runtime startup: no more initial dummy graph, just `output_node_id: None` and an empty graph. The multi-output `Vec<(Box<dyn Output>, RuntimeNodeId)>` was replaced with a single `window_output` field (the Vec only ever had one element).

## Notes for later

- ColorSpace should eventually be attached to the CPU image data directly (currently on ImageData), because we might have several CPU representations in different color spaces
- GPU->GPU format conversion (via a blit render pass) is not yet implemented — `as_gpu_texture_with_format` has a TODO for this
- `convert_image_to_format` still uses `panic!` for unsupported formats — acceptable since it's a private function only called with known formats, but could be converted to `Result` for consistency
