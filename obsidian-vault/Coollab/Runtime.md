
- [ ] Pausing Time should also affect the webcams (and by default make the time play when creating a new project (and maybe a small icon on the preview window telling you that time is paused and this is why your webcam is not moving))

## Followups from [2-TexturePool](../../post-mortems/2-TexturePool.md)

- **Pre-allocation** ([[Performance]]): `pool.preallocate(specs)` called at graph creation. Compiler computes budgets.
- **Per-frame linear scan** ([[Performance]]): `TexturePool::acquire()` is O(pool_size), called many times per frame. Fine for tens of textures; flag for later. Fix: bucket by `(width, height, format)` into `HashMap<TextureKey, Vec<PooledTexture>>` if profiling shows it matters.

## Followups from [6-Uniform Buffer as RuntimeNode](../../post-mortems/6-Uniform%20Buffer%20as%20RuntimeNode.md)

- **Node-managed caching** ([[Performance]]): With `&mut self`, each node could manage its own output cache. Runtime always calls `execute()` and lets the node decide. Simplifies the runtime loop (no version check phase = fewer borrow conflicts).

## Followups from [8-Multipass ISF and Resource System](../../post-mortems/8-Multipass%20ISF%20and%20Resource%20System.md)

- **Content-preserving resize**: When PingPongTextures resize, state is lost. Could optionally upscale/downscale to preserve content.
- **First-frame initialization**: PingPongTexture read side is GPU-uninitialized on first use. ISF shaders typically guard with `if (FRAMEINDEX == 0)`. Could clear to transparent on allocation.

## Followups from [7-Runtime Caching and Resource System](../../post-mortems/7-Runtime%20Caching%20and%20Resource%20System.md)

- Intra-frame texture lifetime optimization: drop intermediate textures as soon as their last consumer finishes so the [[TexturePool]] can reclaim them earlier (e.g. V-blur -> H-blur, V-blur's texture freed right after H-blur runs). Add via compiler-provided "last consumer" annotations - doesn't change the caching model.
- Compiler-side "no-cache" flag on node descriptors: for nodes whose output never benefits from caching (e.g. when both passes of a separated blur need to rerun together, the first pass's cache is never reusable). Spend the memory only where caching actually helps.
- Alternative caching scheme considered and not chosen: nodes hold the outputs of dependencies they need, instead of a central cache. More complex but would have helped intra-frame caching too.

## Code-quality followups

- **Split frame-execution state out of `SharedContext`** (`graph/gpu_context/mod.rs`). `SharedContext` bundles ambient resources (wgpu, variables, flat_colors, texture_pool, caches) with per-frame state (`render_size`, `encoder`). The original motivation (letting `preload` reuse a slimmed ambient context) is gone with `preload` itself (`148-Load Image Split.md`), but the separation still reads better than one bag - and [[Graph Warm-Up]] may want it back, since it needs the ambient half plus a render size it supplies itself.

- `Runtime::render` on an empty `RtFunction` returns a transparent image rather than an error (the `HACK` in `executor.rs`), so "no graph loaded" and "a graph that produced nothing" look identical to the caller. Convenient for the [[Editor]]'s empty state, and wrong for anything that needs to tell a blank on purpose from a blank by accident. The no-output case wants a real design - an outcome enum rather than a made-up image?

- `runtime::ndi` has no user left: only the deprecated `editor-dioxus` called it (`render_loop` went in `216-Shared Runtime and Simulation.md`). Native-only, dead until [[Render Output]] wires NDI into the [[Editor]]. Keep it as the starting point for that, or delete it and let that work start from `63-NDI Output.md`? (`utils::remove_files_if` is unused too.)

## One shared Runtime, executions owned by their callers

Direction set while designing the [[Task]] system, landed as far as instances go in `216-Shared Runtime and Simulation.md` (`Runtime::simulate` -> `Simulation`, a device generation, audio leases). Still to come: the `Runtime` as the single holder of deduplicated pipelines and shader modules (the keyed store, step 3 of the redesign); each caller owns its `Simulation`s and decides when to execute them (the preview, each [[Thumbnail]], each export, each test). The render loop and dispatching to several screens belong to the app (see [[Render Output]]), not the `Runtime`. Buys: an ISF's GPU objects compiled once and shared (cf. [[Pipeline Caching]]), one VRAM budget, parallel tests on one `Runtime`. Becomes urgent with [[Thumbnail]]s, which otherwise each need their own `Runtime`.

- The texture pool across threads: the `strong_count == 1` check is safe behind a `Mutex` (only the pool holds it, nobody can clone it). The real hazard is submission order, and it is what the "single-threaded" comment in `texture_pool.rs` actually protects: with one encoder per execution, A records a read of a texture, drops its last reference before submitting, B acquires the texture, writes and submits first, A submits and reads B's data. A texture may only return to the pool once the encoder that last used it has been submitted (a keep-alive list per encoder, released at submit).
- Per-consumer memory policy (cf. [[Caching]]: the preview optimizes for speed, an export minimizes memory). A burst of thumbnails must not evict what the live output reuses every frame, so pooled resources carry an owner or a priority.
- Shared caches stay off the live frame's critical path: never create a pipeline while holding a cache lock. Deduplicate in-flight creations as keyed `Dedup` tasks, the same mechanism as the [[Compiler]]'s shared ISF artifacts.
- Per-instance state (frame history, switcher, video players) stays in the instance.
- Who delivers GPU completions once there are several render loops (output windows on their own threads, as `runtime::render_loop` did for `editor-dioxus`): today the editor's frame calls `Runtime::poll_device` after the Gpu lane, because a `map_async` callback (every `PendingReadback`) only fires when some thread submits or polls the device, and a cached frame submits nothing (`192-Task System.md`). With one shared device, any loop's poll delivers every callback, so several loops make it easier, not harder - but which thread owns the Gpu lane, and whether the poll moves into the `Runtime` (one "reactor step" per frame of whoever renders), is decided with the shared `Runtime` itself. Until then the editor's one call stays.
- Planned together with the update/render split, IR mutation and the cache redesign: [[Runtime Redesign]].

## Execution-model redesign
- Planned in `C:\Users\fouch\.claude\plans\pasted-content-id-9750-context-calm-walrus.md` (outside the repo). Each step lands with its own post-mortem; the section above is what step 1 implements.
	- Step 1: a shared `Runtime` holding only resources, a caller-owned `Simulation` (the preview, each export, each test), a device generation, an audio lease.
	- Step 2: warm-up of device objects (shader modules, pipelines) at instantiation, off the UI thread - see [[Graph Warm-Up]].
	- Step 3: content-hashed keys computed centrally, demand-driven execution from the roots, one `CacheStore` under a measured memory budget (textures, buffers, device objects, loaded assets), the encoder without `OpKind::Cpu`/`Gpu`.
	- Step 4: step/render split (render is pure), state out of the code into the `Simulation`, the flat `Module` of content-addressed functions called by the executor (the switcher, per-channel, frame-history fallbacks).
	- Step 5: mutation in the IR (SSA resources, in place when safe), the generic state node, compute passes that stop owning their targets - see [[Execution Model]] and [[Compute Shader]].
	- Step 6: async ops (`Ready | Wait`), `EvaluationMode::{Live, Await}`.
