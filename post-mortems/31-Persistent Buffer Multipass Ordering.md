# Persistent Buffer Multipass Ordering

*2026 March 15*

*The mechanism below (`named_buffer_sources`, ping-pong textures) is gone: a persistent target is now a state (`331-Foreign Code Composed as Functions.md`). The ordering it established is kept - a pass reading the buffer before its write this frame reads the last frame's, after it this frame's.*

## Problem

In multi-pass ISF shaders with persistent (ping-pong) buffers, the first frame was transparent. Pass 1 (which reads a persistent buffer written by Pass 0) had no dependency edge on Pass 0, so `petgraph::algo::toposort` could execute them in the wrong order.

## Root Cause

The compiler treated persistent and transient buffers differently when updating `named_buffer_sources` after compiling each pass:

- **Transient buffers:** source updated to `Texture2dSourceDesc::RuntimeNode` -> creates a dependency edge
- **Persistent buffers:** source kept as `Texture2dSourceDesc::PingPongRead` -> no dependency edge (since `collect_nodes_we_depend_on()` ignores `PingPongRead`)

When Pass 1 executed before Pass 0, it read an uninitialized ping-pong texture, falling back to a transparent placeholder.

## Fix

Remove the `persistent_resource_id.is_none()` condition: all buffers (persistent and transient) now update `named_buffer_sources` to `RuntimeNode` after their writing pass. This creates the dependency edge ensuring correct topological ordering.

### Why this is safe

- **Pass 0's own bind groups are unaffected** - `named_buffer_sources` is updated *after* compiling each pass, so a pass still reads its own buffer via `PingPongRead` (previous frame's data, or transparent on frame 0). This preserves the accumulation pattern (Game of Life, motion blur, etc.).
- **Same data either way** - after `acquire_for_write_and_swap_textures()` swaps the ping-pong, both `read_texture()` (PingPongRead path) and the node output cache (RuntimeNode path) point to the same texture.
- **Version tracking preserved** - `node_version(pass_0_id)` changes every frame just like `resource_version(resource_id)` did.
