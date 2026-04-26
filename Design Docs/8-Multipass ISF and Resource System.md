# Multipass ISF Shaders and Resource System

*2026-03-01*

## Problem

ISF shaders can have multiple passes (`PASSES` metadata) and persistent buffers (`PERSISTENT: true`). We needed:
1. One `RtnFullscreenShader` per pass (instead of one per shader)
2. A resource system for persistent cross-frame textures (PingPongTexture)
3. Configurable render targets (pool texture vs ping-pong write side)
4. Configurable output format (Rgba8Unorm vs Rgba32Float for FLOAT passes)

## Decision 1: PASSINDEX as `#define` (not a uniform)

Each pass gets `#define PASSINDEX <i>` injected at GLSL->naga compilation time. This means each pass has its own naga module and pipeline.

**Why**: Enables dead code elimination per pass. ISF shaders branch on PASSINDEX extensively — hardcoding it lets the compiler optimize away unused branches. Also removes the need for a PASSINDEX uniform. And since passes don't necessarily have the same render target format, we would have been forced to duplicate the render pipeline at least in some cases anyways.

**Alternative rejected**: PASSINDEX as a runtime uniform. Would share a single pipeline across passes, but prevents dead code elimination and adds the complexity of a per-pass uniform value.

## Decision 2: PingPongRead as a separate Texture2dSourceDesc variant

Added `Texture2dSourceDesc::PingPongRead { resource_id }` instead of using `RuntimeNode { id: self_id }` for self-referencing persistent buffers.

**Why**:
1. **Avoids topological sort cycles**: Using `RuntimeNode { id: self_id }` would create a self-edge, breaking `petgraph::toposort()`.
2. **Clarity**: Makes it explicit that we read from a persistent resource's read side, not from another node's output.

> Previous design doc (2026-02-28) noted: "I think this is not necessary, we can always read from the output data of a node." After implementing the compilation loop, it became clear this IS necessary for the topological sort reason.

## Decision 3: Resource version tracking IS necessary

PingPongTexture tracks `version: u64`, bumped on each swap. `VersionContext::resource_version()` exposes it.

> Previous design doc (2026-02-28) noted: "I think this part is not necessary." It turns out it is.

**Why**: Consider `feedback_mosh.fs` where pass 0 writes to `maskBuffer` and pass 2 reads from it. Without hashing the resource version, pass 2 wouldn't detect that `maskBuffer` was updated by pass 0 earlier in the same frame.

**Correctness trace** (`game_of_life.fs`, self-referencing):
- Frame N-1: execute -> swap -> PP version=5. Cached hash = H(UBO=10, PP=5)
- Frame N, TIME paused: version() sees UBO=10, PP=5 -> hash matches -> skip
- Frame N, TIME running: version() sees UBO=11, PP=5 -> hash differs -> execute -> swap -> PP=6

## Decision 4: Bind groups BEFORE acquire_for_write

In `RtnFullscreenShader::render()`, bind groups must be created BEFORE calling `acquire_for_write_and_swap_textures()`.

**Why**: `make_bind_group` for PingPongRead calls `read_texture()` which returns the pre-swap state (last frame's data). After acquire_for_write, the indices swap and `read_texture()` would return the yet-to-be-written data instead.

For cross-pass reads in the same frame (a later pass reading a persistent buffer written by an earlier pass): after the earlier pass's swap, `read_texture()` returns the just-written data. This is correct because we want to read the latest data that has now been written by the previous pass.

## Decision 5: No size field in PingPongTextureDesc

PingPongTexture uses `render_size` dynamically (from ExecutionContext) instead of storing a fixed size in the descriptor.

**Why**: Handles window resize naturally. On resize, the PingPongTexture detects the size mismatch and reallocates (losing state, which is acceptable, and we might preserve it in the future by upscaling/downscaling it).

## Decision 6: Result returns instead of panicking

`ResourceStore::ping_pong_mut()`, `ResourceStore::resource_version()`, and `RuntimeNode::version()` all return `Result`.

**Why**: Panicking on missing resources would crash the app on any compiler bug or graph construction error. Returning Result lets the Runtime surface errors gracefully. The version() -> Result change cascaded naturally since `version()` now calls `ctx.resource_version()` which can fail.

## Decision 7: Shared UBO across all passes

All passes of a multipass ISF shader share a single `RtnUniformBuffer` node.

**Why**: All passes use the same UBO layout (same ISF inputs, same built-in uniforms like TIME). PASSINDEX is NOT in the UBO (it's a `#define`). Creating separate UBO nodes per pass would waste memory and compute for identical data.

## Decision 8: Named buffer source evolution

During per-pass compilation, named buffer texture sources evolve:
- All persistent buffers start as `PingPongRead { resource_id }` (so a pass reading its own buffer gets previous frame's data)
- After compiling each pass, if it writes to a buffer (persistent or transient), subsequent passes' source for that buffer is updated to `RuntimeNode { id }`

**Why**: The `RuntimeNode` source creates a dependency edge in the runtime graph, ensuring correct topological execution order. Without it, a later pass reading a persistent buffer written by an earlier pass had no ordering guarantee, causing transparent first frames. See `32-Persistent Buffer Multipass Ordering.md`.

## Notes for Later

- **NoCaching optimization**: Transient intermediate pass outputs don't need cross-frame caching since all passes in a chain depend on the same UBO (they skip/execute together). Compiler could mark them to free textures earlier. Deferred — correctness-neutral, memory optimization only.
- **Content-preserving resize**: When PingPongTextures resize, state is lost. Could optionally upscale/downscale to preserve content.
- **UpdateRate integration**: `game_of_life.fs` needs `UpdateRate::FixedInterval` to limit execution to e.g. 1 update/sec. Planned in the previous design doc, not yet implemented.
- **First-frame initialization**: On first use, the PingPongTexture read side is GPU-uninitialized. ISF shaders typically handle this via `if (FRAMEINDEX == 0)` guards. We may want to clear to transparent on allocation.
