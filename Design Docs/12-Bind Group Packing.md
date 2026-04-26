# Bind Group Packing

*2026-03-04*

## Context

wgpu has a hard limit of 8 bind groups (even on native). Multi-pass ISF shaders like Bloom use many named buffer textures — each texture was in its own bind group, plus separate groups for each UBO. Bloom needed 8 textures + 2 UBOs = 10 bind groups, exceeding the limit.

## Key Decisions

### 2 bind groups organized by update frequency

**Group 0 (shared across all passes):** Main UBO (at binding 0) + imported images + input images. This group is identical for every pass.

**Group 1 (per-pass):** RENDERSIZE UBO (at binding 0) + named buffer textures. This group varies per pass because each pass reads different named buffers.

Bloom goes from 10 bind groups to 2 (with 1 and 25 bindings respectively). Well within the limit (max bindings per group is ~1000).

#### Alternatives considered

- **One bind group per resource (status quo):** Simple but exceeded the 8-group limit for multi-pass shaders.
- **Single bind group for everything:** Would work, but prevents the future optimization of reusing Group 0's bind group object across passes (since its contents don't change). Also loses semantic clarity.
- **Split by resource type (textures vs UBOs):** Doesn't match update frequency — imported images change at the same rate as the main UBO, not at the per-pass rate.

### BindGroupDesc as struct wrapping Vec of entries

Previously `BindGroupDesc` was a flat enum (`UniformBuffer { node_id }` | `Texture2d(desc)`), and a `Vec<BindGroupDesc>` represented all the bind groups. Now `BindGroupDesc` is a struct with `entries: Vec<BindGroupEntryDesc>`, and a `Vec<BindGroupDesc>` represents the groups (typically 2). Same pattern for `BindGroupLayoutDesc` / `BindGroupLayoutEntryDesc`.

### "Entry" naming (not "binding")

We chose "entry" for the items within a bind group (`BindGroupEntryDesc`, `BindGroupLayoutEntryDesc`) to match wgpu's own API naming (`wgpu::BindGroupEntry`, `wgpu::BindGroupLayoutEntry`). "Binding" was considered but rejected since it could be confused with the numeric binding index.

We use `group_index` in the compiler to refer to the bind group number, matching the WGPU terminology, rather than `set_index` which is the GLSL/Vulkan terminology.

### Two-phase bind group creation

`make_bind_group` uses a two-phase approach:
1. **Phase 1 (resolve textures):** Iterate entries, resolve all texture sources to `PooledTexture`. This needs `&mut ExecutionContext` because `ImageData::as_gpu_texture()` may lazily upload CPU images to the GPU.
2. **Phase 2 (build GPU entries):** With all textures resolved, create views, samplers, and size buffers, and build the `wgpu::BindGroupEntry` array. Only needs immutable access.

This avoids borrow checker issues with holding mutable references during bind group construction.

## Notes for Later

- **Reuse Group 0 bind group across passes:** Since Group 0 is identical for all passes of the same ISF, we could create it once and reuse it. Currently recreated each frame per pass.
- **Bind group caching across frames:** Both groups could be cached when inputs haven't changed (version tracking already exists).
