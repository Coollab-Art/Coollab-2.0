# Node Output Caching

## Problem

Every node re-executes every frame, even when its inputs haven't changed. For static scenes or when only one variable changes, this is wasteful.

## Chosen Approach: Version-based Pull Model

Each node implements a `version()` method that hashes all its inputs and returns a `NodeVersion`. The Runtime compares this with the cached version to decide whether to re-execute.

### How it works

- `Variable` has a `version: u64` field (`#[serde(skip)]`). `Blackboard::set()` auto-bumps. `bump_version()` for in-place mutations.
- Each `RuntimeNode` implements `version(&self, ctx: &VersionContext) -> NodeVersion`. The node is responsible for checking ALL its inputs: variables, runtime nodes, render_size, etc.
- `VersionContext` provides helpers: `node_version(id)`, `variable_version(id)`, `internal_variable_version(id)`.
- The Runtime stores `node_caches: HashMap<NodeIndex, NodeOutput>` and operates on it in-place — no separate per-frame map. Cache hits just `continue`, cache misses overwrite the entry.

### delta_time special case

> "For delta_time this means that they need to rerun whenever delta_time is not 0."

We bump `delta_time`'s version whenever it's non-zero (time is advancing). When time is paused and delta_time is 0 for multiple frames, the version stays stable and dependent nodes stay cached.

## Alternatives Considered

### Change-tracking mechanism

| Approach                                     | Pros                                                     | Cons                                                                               | Why not                               |
| -------------------------------------------- | -------------------------------------------------------- | ---------------------------------------------------------------------------------- | ------------------------------------- |
| **Version numbers (chosen)**                 | Simple, no allocations, each node pulls what it needs    | Must hash every frame even for cache hits                                          | Hashing is cheap compared to GPU work |
| Push notifications (dirty flags + callbacks) | No per-frame cost for unchanged nodes                    | Complex wiring, requires registering/unregistering observers, hard to reason about | Complexity not justified              |
| Content hashing (hash the actual bytes)      | Catches changes regardless of source                     | Expensive for large data (textures), defeats the purpose                           | Too slow                              |
| Incremental computation (Salsa-style)        | Automatic dependency tracking, fine-grained invalidation | Heavy framework dependency, overkill for our use case                              | Over-engineered                       |

### Version granularity

| Approach                          | Pros                                                         | Cons                                          | Why not    |
| --------------------------------- | ------------------------------------------------------------ | --------------------------------------------- | ---------- |
| **Per-variable version (chosen)** | Fine-grained, only re-execute when relevant variables change | One u64 per variable                          | Worth it   |
| Global Blackboard version         | Simple                                                       | One variable change invalidates all nodes     | Too coarse |
| Byte comparison                   | No version tracking needed                                   | Expensive for large data, must read old value | Slow       |

### Cache ownership

| Approach                                  | Pros                                                                | Cons                                                                        | Why not                                                             |
| ----------------------------------------- | ------------------------------------------------------------------- | --------------------------------------------------------------------------- | ------------------------------------------------------------------- |
| **External (Runtime owns `node_caches`)** | Nodes stay `&self`, simple, cache survives node recreation          | Nodes can't hold private persistent state                                   | Future Resource system handles persistent state                     |
| Internal (each node owns its cache)       | Nodes can hold private state (persistent buffers, feedback history) | Requires `&mut self` on `execute()`, borrow checker issues with the DiGraph | Decided persistent buffers should be external via a Resource system |

> "Actually I am convinced that persistent buffers should be handled outside of the node. Also ideally runtime nodes are quite atomic, so we shouldn't hardcode ISF multi pass behaviour into them. Instead a multi pass ISF should generate several RtnFullscreenShader nodes, and they should share persistent buffers with a system a ResourceId or something."

**Update (2026-02-28)**: We switched `execute()` to `&mut self` when implementing `RtnUniformBuffer` — nodes can now hold private persistent state (GPU buffers, version snapshots) directly. The external cache (`node_caches`) still exists for the Runtime's version check, but persistent state lives on the node. See `2026-02-28 Uniform Buffer as RuntimeNode.md`.

**Update (2026-02-28)**: Revisited this decision with `&mut self` in place. Confirmed runtime-managed caching is still the right choice. Also designed UpdateRate metadata and a Resource system with PingPongTexture for feedback patterns. See `2026-02-28 1-Runtime Caching and Resource System.md`.

### version() return type

| Approach                                                                                 | Pros                                                           | Cons                                                                     | Why not               |
| ---------------------------------------------------------------------------------------- | -------------------------------------------------------------- | ------------------------------------------------------------------------ | --------------------- |
| **`NodeVersion` enum with `NeverChanges` / `DependsOn(u64)` / `AlwaysChanges` (chosen)** | Explicit, self-documenting, allows optimized handling per case | Slightly more code                                                       | Worth the clarity     |
| `Option<u64>` (`None` = always re-execute)                                               | Simpler type                                                   | `None` is ambiguous — "always changes" or "never changes"?               | Not expressive enough |
| `u64` only (depend on frame_index for always-execute)                                    | Simplest                                                       | Couples to frame_index semantics; frame_index might not bump when paused |                       |

> "Instead of depending on frame index it would be cleaner to have an explicit 'i change every frame' option."

### Who checks dependencies

| Approach                                                     | Pros                                                              | Cons                                                                                                    | Why not                                            |
| ------------------------------------------------------------ | ----------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------- | -------------------------------------------------- |
| **Each node checks its own dependencies in `version()`**     | Full control, node-specific logic, no generic dependency tracking | Slightly more code per node type                                                                        | Simpler overall, allows node-specific optimization |
| Runtime checks dependencies, node only checks its own inputs | Less code per node                                                | Generic struct with `image_path: Option<PathBuf>` is ugly, can't handle node-specific sources elegantly |                                                    |

### In-place vs separate cache map

| Approach                                                   | Pros                                                                    | Cons                                                                               | Why not              |
| ---------------------------------------------------------- | ----------------------------------------------------------------------- | ---------------------------------------------------------------------------------- | -------------------- |
| **In-place `self.node_caches` (chosen)**                   | No allocation, no copy, lazy mutations (CPU->GPU) persist automatically | —                                                                                  | Simpler              |
| Separate `node_outputs` map, assigned back at end of frame | Clearer separation of "this frame" vs "cached"                          | Extra HashMap, clone for every cache hit, `self.node_caches = node_outputs` at end | Unnecessary overhead |

## Implementation Details

### Per-node version() implementations

- **RtnTransparent**: `NeverChanges` — output is always a 1x1 transparent pixel
- **RtnLoadImage**: `DependsOn(image_library.version(path))` — changes when image is hot-reloaded
- **RtnFullscreenShader**: `DependsOn(hash)` — walks all bind group descriptors, hashing variable versions, dependency versions, and render_size

### Cache clearing

- `set_runtime_graph()` clears `node_caches` (new graph = new node indices)
- `resize()` clears `texture_pool` but NOT `node_caches` — render_size is hashed, so nodes that depend on it will naturally re-execute

## Future Work

- **Compiler dependency analysis**: The compiler should analyze which uniforms an ISF shader actually uses (TIME, TIMEDELTA, RENDERSIZE) to only hash the ones that matter. Currently all declared uniforms are hashed.
- **Bind group caching**: Cache GPU bind groups across frames when inputs haven't changed (separate from node output caching). The uniform buffer itself is now persistent (see `2026-02-28 Uniform Buffer as RuntimeNode.md`), but the `wgpu::BindGroup` objects are still recreated each frame.
- **Resource system**: For persistent buffers (ISF multipass) and Feedback nodes. Nodes would reference resources by `ResourceId`. The Resource system would own the data externally, and `version()` would hash the resource's version. Ring-buffer pattern for N-frame history (Feedback keeping last 10 frames). See `2026-02-28 1-Runtime Caching and Resource System.md` for the full design (PingPongTexture, OutputTargetDesc, etc.).
- **Image hot-reload**: `ImageLibrary` already has `version` per entry. When a file watcher detects a change, bump the version — `RtnLoadImage::version()` will see the change and re-execute.
