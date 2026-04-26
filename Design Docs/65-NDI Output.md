# NDI Output

*2026-04-07*

## NDI SDK Loading: Dynamic (libloading) vs Static Linking

We need the NDI runtime DLL at runtime. Three approaches were considered:

### Alternative 1: Static linking against the NDI SDK
- Requires the NDI SDK installed on every dev machine
- The `.lib` is an import library — still needs the DLL at runtime, and it must be in PATH
- License concerns: embedding NDI code in the binary may require a redistribution agreement with Vizrt

### Alternative 2: grafton-ndi crate (tried, then reverted)
- Well-maintained Rust bindings (v0.11, heading toward 1.0)
- Uses `build.rs` with `bindgen` to generate bindings from SDK headers — compile-time safety
- But: requires the NDI SDK at build time, and the DLL must be in PATH at runtime (same problem as static linking)
- We tried it behind a Cargo feature flag, but the user wanted no build-time SDK dependency

### Chosen: Hand-rolled FFI + libloading
- Only ~5 FFI functions needed (initialize, destroy, send_create, send_destroy, send_send_video_v2)
- No SDK needed at build time — the DLL is loaded dynamically at runtime
- Graceful fallback: if NDI isn't installed, we show an error in the UI with install links and a manual path input
- Risk: struct layout mismatches are silent bugs (no compile-time validation against SDK headers). Mitigated by the NDI send API being tiny and stable (unchanged since NDI 4)

## NDI Runtime DLL Discovery

Search order:
1. `NDILIB_REDIST_FOLDER` env var (official, set by some NDI installers)
2. Platform-specific search (recursive scan of `C:\Program Files\NDI\` on Windows, standard lib paths on Linux/macOS)
3. Manual path input in the UI (user can provide a folder or direct DLL path)

We considered adding a custom `NDI_RUNTIME_PATH` env var but removed it — we shouldn't invent unofficial env vars when the UI manual path covers the same use case.

## Architecture: Separate NdiOutput vs Generic RenderLoop

The existing `RenderLoop` is tightly coupled to wgpu surfaces (VSync pacing via `get_current_texture()`, `TextureBlitter`, `SurfaceConfiguration`). NDI needs fundamentally different behavior: GPU readback to CPU, network send, timer-based frame pacing.

We chose a separate `NdiOutput` struct (parallel to `OutputWindow`) with its own render thread, rather than abstracting `RenderLoop` into a generic framework. Two consumers don't justify the abstraction complexity.

## GPU Readback: Async Pipelined

Added `submit_readback()` on `ImageData` that returns a `PendingReadback` without blocking. The NDI thread pipelines this: send frame N-1 to NDI while submitting readback for frame N. One frame of latency, no GPU stalls.

This lives on `ImageData` (not a separate struct) because GPU→CPU conversion is a general capability needed throughout the runtime graph.

## Future Work / TODOs

- NDI sender name change requires recreating the sender (currently ignored in `UpdateConfig`)
- The macOS and Linux NDI discovery paths are untested
- Double-buffered async readback could further reduce latency (submit copy for frame N, read frame N-1's result concurrently with rendering frame N+1)