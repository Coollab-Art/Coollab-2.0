# Runtime Caching, Update Rate, and Resource System

*2026 February 28*

## Problem

With `execute(&mut self)` on RuntimeNode, nodes can now hold persistent state. This reopened the question: should output caching move from the Runtime into individual nodes? And how do we handle persistent cross-frame textures for patterns like ping-pong (Game of Life)?

## Decision 1: Keep Runtime-Managed Caching

We keep the current system: Runtime owns `node_caches`, calls `version()` before `execute()`, and decides whether to skip execution.

### Why runtime-managed wins for our use case

- **Impossible to forget**: Every node gets caching automatically. A new RuntimeNode implementor can't accidentally skip caching - the runtime handles it
- **Single place to understand**: The entire caching decision is ~10 lines in `runtime.rs`. One place to debug, profile, and log
- **Consistent**: All nodes use the same `NodeVersion` enum + version-comparison logic. No risk of one node having a subtly different staleness check
- **Clean separation**: `execute()` = produce output. `version()` = describe dependencies. Nodes don't mix caching logic into their core work

### Why node-managed caching was tempting

- Eliminates `version()` / `execute()` drift risk (forgetting to hash a new input in `version()`)
- Nodes have full control over caching strategy (partial recomputation, time-based expiry) (e.g. RtnUniformBuffer wouldn't have to duplicate the checking of variable version)
- Natural fit for `&mut self`

### Why we rejected node-managed caching

- **Boilerplate**: Every node needs cached output field + version field + comparison logic
- **Dependency reading problem**: Other nodes need to read a dependency's output. With node-managed caching, either nodes expose their cache via a trait method (essentially recreating the runtime map), or we use Arc sharing (adds complexity). Either way, the shared-output-map pattern returns
- **Inconsistent implementations**: Each node independently responsible for correctness of its staleness check

### Intra-frame memory optimization (deferred)

We discussed frame-graph-style intra-frame lifetime management: dropping intermediate textures as soon as their last consumer finishes, so the TexturePool can reclaim them earlier. Example: V-blur -> H-blur, where V-blur's texture could be freed right after H-blur runs.

This is a real optimization, but we decided cross-frame caching (avoid recomputation) matters far more than intra-frame memory (save one texture). The two are in tension - caching keeps textures alive, lifetime optimization frees them. We prioritize caching. The intra-frame optimization can be added later via compiler-provided "last consumer" annotations without changing the caching model.

Also the compiler can know that some node outputs actually don't need to be cached. For example if one of the vertical or horizontal pass of a blur needs to rerun, then both need to rerun, so the one that executes first doesn't need to be cached since when its successor executes, itself should re-execute too, there is never a moment where we could reuse a cached result. So the compiler could add a flag on some nodes to tell the runtime to avoid caching them. (There was an alternative idea that caching is done by nodes holding the outputs of other nodes they depend on if they need them, but it introduced more complexity, but would have also helped with intra-frame caching. Not doing this for now.)

- **Cross-frame caching matters most**: Unlike a game engine where everything changes every frame, generative art has mostly static graphs. `LoadImage -> Blur` should never recompute the blur when the image hasn't changed. When time is paused, the app should consume zero GPU resources

## Decision 2: Update Rate as Declarative Node Metadata

Nodes can declare how often they should be allowed to execute:

```rust
pub enum UpdateRate {
    EveryFrame,
    FixedInterval(std::time::Duration),
}
```

Added to the RuntimeNode trait with a default:
```rust
fn update_rate(&self) -> UpdateRate { UpdateRate::EveryFrame }
```

### How the Runtime handles it

- `Runtime` tracks `last_executed_at: HashMap<NodeIndex, Instant>` per node
- For `FixedInterval` nodes: if interval hasn't elapsed since last execution, skip entirely (don't even call `version()`)
- When interval elapses, proceed as normal: call `version()`, check cache, maybe execute
- `Runtime` maintains `node_tick_counts: HashMap<NodeIndex, u64>`, bumped each time a `FixedInterval` node's interval elapses
- `VersionContext` provides `node_tick_count(id)` so nodes can hash their tick in `version()`

### Use case: `game_of_life.fs` (1 update/sec)

- The `game_of_life.fs` shader has `UpdateRate::FixedInterval(Duration::from_secs(1))`
- Its `version()` hashes the tick count (provided by the Runtime)
- Between ticks: runtime skips the node entirely, returns cached output
- When tick fires: runtime bumps tick count -> `version()` hash changes -> `execute()` runs -> node reads from ping-pong read side, writes to write side -> cached output updated

## Decision 3: Resource System for persistent cross-frame data

Persistent, cross-frame data (like ping-pong textures for Game of Life) lives in a Runtime-owned `ResourceStore`, referenced by nodes via `ResourceId`. Resources are created from descriptors at graph build time, persist across frames, and are cleared on `set_runtime_graph()`.

Considered hanging persistent state directly off nodes (now possible thanks to `&mut self`). Rejected for this case: ping-pong is shared between read and write sides of a multipass setup, where multiple nodes need access. A central store keyed by `ResourceId` decouples lifetime from any single node.

## Decision 4: PingPongTexture via output-target descriptor

The shader stays generic - it doesn't know about ping-pong. The descriptor encodes the destination via an `OutputTargetDesc` enum (`NewTexture` for the normal pool path, `PingPongWrite { resource_id }` to grab the write side of a ping-pong resource). `RtnFullscreenShader::execute()` dispatches on it.

The alternative - exposing `PingPongRead`/`PingPongWrite` as first-class concepts inside the shader node - was rejected because it specializes the generic shader for one resource pattern. Future resource types (ring buffers, etc.) would each need their own coupling.

## Decision 5: Cross-frame caching beats intra-frame memory optimization

Considered frame-graph-style intra-frame lifetime management: dropping intermediate textures as soon as their last consumer finishes, so the TexturePool can reclaim them earlier. Example: V-blur -> H-blur, where V-blur's texture could be freed right after H-blur runs.

Rejected in favor of cross-frame caching. The two are in tension: caching keeps textures alive across frames; intra-frame lifetime optimization frees them. Generative art has mostly static graphs (`LoadImage -> Blur` should never recompute when the image hasn't changed), and when time is paused the app should consume zero GPU resources. Cross-frame caching delivers that; intra-frame lifetime saves at most one texture.

The compiler can also tell the runtime that some node outputs don't need to be cached - e.g. for a separated blur, if the V-pass needs to rerun, the H-pass also reruns, so caching the V-pass output is wasted. A flag on the descriptor handles this without changing the caching model.
