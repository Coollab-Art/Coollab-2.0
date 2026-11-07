# TexturePool - Arc-Based Texture Reuse

*2026 February 27*

*Superseded by [219-Cache Store.md](219-Cache%20Store.md) - the pool became the store's free lists, bucketed by spec, an allocation returned when its last holder drops it.*

## Problem

`RtnFullscreenShader` created a new `wgpu::Texture` every frame. GPU texture allocation is wasteful when the spec (size, format, usage) doesn't change between frames. We need a reuse mechanism that also supports future needs: persistent node outputs, feedback nodes, persistent buffers, and the Switcher.

## Chosen Approach: Arc Reference Counting

The pool always holds all textures as `PooledTexture` (newtype around `Arc<wgpu::Texture>`). To determine availability, it checks `Arc::strong_count()`:

- **strong_count == 1** -> only the pool references it -> available
- **strong_count > 1** -> someone else holds a reference -> not available

No explicit release or reclaim step is needed. When external references are dropped (e.g., `node_outputs` goes out of scope), the count auto-decrements, and the texture becomes available on the next `acquire()`.

### Pros

- **Zero-ceremony lifecycle**: no release/reclaim/return-to-pool calls
- **Naturally supports persistent outputs**: cached textures have count >= 2 (pool + cache), so the pool won't give them away

### Cons

- **`Arc::strong_count()` is not officially recommended for synchronization** (Rust docs warn about races). Safe here because execution is single-threaded, but worth noting in comments
- **Linear scan on acquire**: O(N) where N = total pool textures. Fine for tens of textures; may need bucketing by spec for hundreds

## Alternatives Considered

### 1. Simple Acquire/Release Pool (no Arc)

Pool has `available: Vec<wgpu::Texture>`. Nodes call `acquire()` to take a texture out, `release()` to put it back. Runtime explicitly drains `node_outputs` at end of frame ("reclaim step").

**Pros**: Simplest to understand. No Arc overhead.

**Cons**: Requires an explicit reclaim step that could be forgotten. Coupling between pool and `node_outputs` lifecycle. For persistent/feedback textures, need exceptions in the reclaim logic (skip certain textures).

**Why not chosen**: The explicit reclaim step is error-prone, and persistent texture handling becomes complex (need to tag textures as "don't reclaim" or use separate storage for persistent vs transient).

### 2. Drop-Based Auto-Return (Arc<Mutex<Vec>>)

Smart pointers (`WriteTexture`, `ReadTexture`) hold a shared `Arc<Mutex<Vec<wgpu::Texture>>>` "return slot". On drop, the texture is pushed to the return slot. The pool drains the return slot at next `acquire()`.

**Pros**: True auto-release. Can't forget to return textures.

**Cons**: Every smart pointer carries an `Arc<Mutex<...>>` (extra allocation + atomic ops). Interior mutability makes reasoning harder. Two return paths exist (auto-release for smart pointers, manual reclaim for `node_outputs`). `Mutex` is unnecessary in our single-threaded context but required by the pattern.

**Why not chosen**: Over-engineered for the problem. More moving parts than the Arc-counting approach, with no real benefit since our execution is single-threaded.

### 3. Persistent node_outputs (No Pool)

Instead of a pool, keep `node_outputs` as a field on `Runtime` (not a local variable). Each node's texture persists across frames. When a node recomputes, its old texture is overwritten.

**Pros**: Zero pool infrastructure needed. Each node naturally "owns" its texture.

**Cons**: No cross-node reuse (node B can't reuse node A's texture from last frame). After graph topology changes, old textures can't be reused by new nodes. Still need some kind of pooling for graph transitions.

**Why not chosen**: Doesn't solve the general reuse problem. Also, the first frame still creates all textures from scratch. We want persistent node_outputs too (planned next), but as a complement to the pool, not a replacement.

### 4. Static Register Allocation (Compiler-Side)

The Compiler analyzes the graph and assigns fixed texture "slots" to each node. The Runtime pre-allocates all slots at graph creation. Like CPU register allocation.

**Pros**: No runtime allocation at all (all textures pre-created). Predictable VRAM. Enables optimal sharing (liveness analysis).

**Cons**: Requires Compiler changes. Switcher makes counting complex (sum of 2 largest branches). Runtime conversions add unpredictable texture needs. Over-allocates for worst case.

**Why not chosen**: Too complex for now. The dynamic pool is simpler and works well. Pre-allocation can be added later as an optimization via `TexturePool::preallocate()` without changing the Runtime API.

### 5. WriteTexture/ReadTexture Newtypes (Instead of DataOwnership Flag)

Separate newtype wrappers for write access (`WriteTexture`) and persistent read (`ReadTexture`), instead of a single `PooledTexture` with a `DataOwnership` flag on `ImageData`.

**Pros**: Access patterns enforced at the type level.

**Cons**: Redundant with the `DataOwnership` flag - they encode the same information at different points in the lifecycle. Two types to learn vs one type + one flag.

**Why not chosen**: Simpler to have one `PooledTexture` type everywhere and convey ownership via the flag on `ImageData`. Less API surface.

### Arc vs Rc

Must use `Arc` because `Runtime` is stored as `tauri::State<Mutex<Runtime>>`, and `Mutex<T>: Sync` requires `T: Send`. `Rc` is not `Send`.

## Pool clearing strategy

- **On resize**: `pool.clear()` after invalidating the cache. Textures held by others survive via Arc but the pool stops tracking them - correct, since they're the wrong size now.
- **On Switcher subgraph change**: don't clear. Worst-case VRAM is what we must support; textures may be reused when switching back.

## Eager vs lazy CPU->GPU conversion

Considered eagerly converting CPU outputs to GPU right after node execution (would let `node_outputs` stay `&HashMap` in `ExecutionContext`, simpler borrow story).

Chose lazy conversion via `as_gpu_texture()`: in the future we'll have CPU nodes whose outputs are only consumed by other CPU nodes, and creating a GPU texture nobody uses is wasteful. Cost: `node_outputs` becomes `&mut HashMap` to allow `as_gpu_texture()` to mutate entries - slightly more permissive than ideal, but acceptable for internal code.

## Naming

- `DataOwnership` (not `TextureOwnership`) - ownership is about the node's output semantics, not specific to GPU textures. A CPU image from a persistent buffer is also "might change".
- `WontChange` / `MightChange` (not `Transient` / `Persistent`) - describes what the consumer needs to know.
- `ImageData` (not `Texture2dData`) - "image" is the right abstraction level. CPU images aren't textures.
- `as_gpu_texture()` follows the Rust `as_*` convention for type conversions.
