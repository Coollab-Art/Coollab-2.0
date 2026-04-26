# TexturePool — Arc-Based Texture Reuse

*2026-02-27*

## Problem

`RtnFullscreenShader` created a new `wgpu::Texture` every frame. GPU texture allocation is wasteful when the spec (size, format, usage) doesn't change between frames. We need a reuse mechanism that also supports future needs: persistent node outputs, feedback nodes, persistent buffers, and the Switcher.

## Chosen Approach: Arc Reference Counting

The pool always holds all textures as `PooledTexture` (newtype around `Arc<wgpu::Texture>`). To determine availability, it checks `Arc::strong_count()`:

- **strong_count == 1** -> only the pool references it -> available
- **strong_count > 1** -> someone else holds a reference -> not available

No explicit release or reclaim step is needed. When external references are dropped (e.g., `node_outputs` goes out of scope), the count auto-decrements, and the texture becomes available on the next `acquire()`.

### Pros

- **Zero-ceremony lifecycle**: no release/reclaim/return-to-pool calls
- **Naturally supports persistent outputs**: cached textures have count ≥ 2 (pool + cache), so the pool won't give them away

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

**Cons**: Redundant with the `DataOwnership` flag — they encode the same information at different points in the lifecycle. Two types to learn vs one type + one flag.

**Why not chosen**: Simpler to have one `PooledTexture` type everywhere and convey ownership via the flag on `ImageData`. Less API surface.

### Arc vs Rc

Must use `Arc` because `Runtime` is stored as `tauri::State<Mutex<Runtime>>`, and `Mutex<T>: Sync` requires `T: Send`. `Rc` is not `Send`.

## Implementation Details

### Key Types

- `TexturePool` — owns `Vec<PooledTexture>`, has `acquire()` and `clear()`
- `PooledTexture` — newtype `Arc<wgpu::Texture>`, implements `Deref` to `wgpu::Texture`
- `TextureSpec` — `(ImageSize, format, usage)` for pool matching
- `ImageData` — holds `Option<CpuImage>` + `Option<PooledTexture>` + `DataOwnership`. CPU and GPU are two representations of the same image; `as_gpu_texture()` lazily converts and caches
- `DataOwnership` — `WontChange` / `MightChange` flag on `ImageData` (for future Feedback nodes). Lives on `ImageData`, not on `PooledTexture`, because the pool manages texture resources and shouldn't know about ownership semantics

### Pool Clearing Strategy

- **Resize**: `pool.clear()` after invalidating cache. Empties pool entirely. Textures held by others survive via Arc but pool stops tracking them — correct because they're the wrong size
- **Switcher subgraph change**: Don't clear. Worst-case VRAM is what we must support; textures may be reused when switching back

### RuntimeData Refactor: ImageData with Lazy CPU->GPU Conversion

Previously `RuntimeData` was an enum with two variants (`GpuTexture2d(GpuTexture2d)`, `CpuImage(CpuImage)`). A separate `GpuTexture2d` struct held `PooledTexture` + `TextureOwnership`. CPU->GPU conversion (`convert_cpu_image_to_gpu_texture_2d`) created a new texture outside the pool every time it was called.

Now `RuntimeData` has a single `Image(ImageData)` variant. CPU and GPU are two representations of the same image data:

```rust
pub struct ImageData {
    pub cpu: Option<CpuImage>,
    pub gpu: Option<PooledTexture>,
    pub ownership: DataOwnership,
}
```

`as_gpu_texture()` lazily converts CPU->GPU via the pool and caches the result. The `GpuTexture2d` struct was dropped — `PooledTexture` and `DataOwnership` now live directly on `ImageData`.

#### Alternatives for lazy conversion

**Eager conversion** (convert right after node execution, before inserting into `node_outputs`): Would keep `node_outputs` as `&HashMap` (immutable) in `ExecutionContext`. Simpler borrow story. But wasteful if a CPU node's output is only consumed by other CPU nodes.

**Why we chose lazy**: "In the future we might have a few nodes that want CPU images and it would be a waste to create a GPU texture that no one uses." `node_outputs` is `&mut HashMap` in `ExecutionContext` to allow `as_gpu_texture()` to mutate entries. This is slightly more permissive than ideal (allows structural changes to the map, not just value mutations), but acceptable for internal code.

#### Naming decisions

- `DataOwnership` (not `TextureOwnership`): ownership is about the node's output semantics, not specific to GPU textures. A CPU image from a persistent buffer is also "might change."
- `WontChange` / `MightChange` (not `Transient` / `Persistent`): describes what the consumer needs to know — will this data change or not?
- `ImageData` (not `Texture2dData`): "image" is the right abstraction level. CPU images aren't textures.
- `as_gpu_texture()` (not `ensure_gpu()`, `gpu_texture()`, etc.): follows Rust `as_*` convention for type conversions.

## Future Work

1. **Persistent node_outputs** (next): Keep node outputs alive across frames, only recompute when inputs change. The pool already supports this.
2. **Feedback node**: Hold `PooledTexture` across frames. Check `DataOwnership` to decide blit vs claim. Need to solve `RuntimeNode::execute(&self)` mutability (currently immutable).
3. **Persistent buffers (ISF "buffer")**: Node holds `PooledTexture` permanently, outputs with `MightChange`. On resize: drop and re-acquire.
4. **Pre-allocation**: `pool.preallocate(specs)` called at graph creation. Compiler computes budgets.
5. **CPU->GPU conversion caching**: Done — `ImageData::as_gpu_texture()` lazily converts and caches via the pool.
