
- [ ] Pausing Time should also affect the webcams (and by default make the time play when creating a new project (and maybe a small icon on the preview window telling you that time is paused and this is why your webcam is not moving))

## Followups from [2-TexturePool](../../post-mortems/2-TexturePool.md)

- **Feedback node** ([[Performance]]): Hold `PooledTexture` across frames. Check `DataOwnership` to decide blit vs claim. Need to solve `Operation::execute(&self)` mutability (currently immutable).
- **Pre-allocation** ([[Performance]]): `pool.preallocate(specs)` called at graph creation. Compiler computes budgets.
- **Per-frame linear scan** ([[Performance]]): `TexturePool::acquire()` is O(pool_size), called many times per frame. Fine for tens of textures; flag for later. Fix: bucket by `(width, height, format)` into `HashMap<TextureKey, Vec<PooledTexture>>` if profiling shows it matters.

## Followups from [3-ImageLibrary](../../post-mortems/3-ImageLibrary.md)

- **Hot-reload**: File watching + version bumping deferred. The `version` field and `version()` method are in place. When a file changes, `reload()` would re-load, bump version, and the next frame would pick up the new data.

## Followups from [5-Node Output Caching](../../post-mortems/5-Node%20Output%20Caching.md)

- **Bind group caching** ([[Performance]]): Cache GPU bind groups across frames when inputs haven't changed. The uniform buffer is now persistent, but `wgpu::BindGroup` objects are still recreated each frame.
- **Image hot-reload**: `ImageLibrary` already has per-entry `version`. Wire up a file watcher to bump it.

## Followups from [6-Uniform Buffer as RuntimeNode](../../post-mortems/6-Uniform%20Buffer%20as%20RuntimeNode.md)

- **Node-managed caching** ([[Performance]]): With `&mut self`, each node could manage its own output cache. Runtime always calls `execute()` and lets the node decide. Simplifies the runtime loop (no version check phase = fewer borrow conflicts).
- **Bind group caching** ([[Performance]]): GPU buffer is reused, but the `wgpu::BindGroup` is still recreated each frame. Cache when the buffer handle hasn't changed.

## Followups from [8-Multipass ISF and Resource System](../../post-mortems/8-Multipass%20ISF%20and%20Resource%20System.md)

- **Content-preserving resize**: When PingPongTextures resize, state is lost. Could optionally upscale/downscale to preserve content.
- **First-frame initialization**: PingPongTexture read side is GPU-uninitialized on first use. ISF shaders typically guard with `if (FRAMEINDEX == 0)`. Could clear to transparent on allocation.

## Followups from [12-Bind Group Packing](../../post-mortems/12-Bind%20Group%20Packing.md)

- **Reuse Group 0 bind group across passes** ([[Performance]]): Group 0 is identical for all passes of the same ISF — could create once and reuse. Currently recreated per-pass per-frame.
- **Bind group caching across frames** ([[Performance]]): Both groups could be cached when inputs haven't changed (version tracking already exists).

## Followups from [7-Runtime Caching and Resource System](../../post-mortems/7-Runtime%20Caching%20and%20Resource%20System.md)

- Intra-frame texture lifetime optimization: drop intermediate textures as soon as their last consumer finishes so the [[TexturePool]] can reclaim them earlier (e.g. V-blur -> H-blur, V-blur's texture freed right after H-blur runs). Add via compiler-provided "last consumer" annotations - doesn't change the caching model.
- Compiler-side "no-cache" flag on node descriptors: for nodes whose output never benefits from caching (e.g. when both passes of a separated blur need to rerun together, the first pass's cache is never reusable). Spend the memory only where caching actually helps.
- Alternative caching scheme considered and not chosen: nodes hold the outputs of dependencies they need, instead of a central cache. More complex but would have helped intra-frame caching too.

## Code-quality followups

- **Sampler builder duplicated.** `SamplerCache::get_or_create` (`sampler_cache.rs`) and `texture_blitter/mod.rs` both build a ClampToEdge sampler with `mag/min/mipmap = filter`. Configs differ on anisotropy / label / `SamplerBindingType`, so unifying probably waits until "address mode configurable per texture binding" (`sampler_cache.rs:33` TODO) is resolved. Low priority.
- **Split frame-execution state out of `SharedContext`** (`graph/gpu_context.rs`). `SharedContext` bundles ambient resources (wgpu, variables, image_library, texture_pool, caches) with per-frame state (`render_size`, `encoder`). Factoring the frame state out would let `preload` reuse the slimmed ambient context directly, likely removing the separate `PreloadContext` added in `90-LoadImage Path Pin and Preload Context.md`. Deferred there because it ripples through `execute_graph` and `OpSequence::execute`.