# Embedded Preview

*2026 March 22*

*Superseded - the Dioxus/Blitz (Vello `CustomPaintSource`) preview described here was abandoned in favor of the egui `editor` app (see [46-UI Framework Evaluation.md](46-UI%20Framework%20Evaluation.md) for the framework evaluation).*

## Context

The Tauri editor was replaced with a Dioxus Native (Blitz) editor. The preview panel needed re-implementation to show the rendered shader output inline in the UI window.

## Alternative: Separate output window (previous approach)

The old approach used a dedicated wgpu `OutputWindow` with its own device and surface, rendered from `about_to_wait()`.

- Pro: Simple, no dependency on Blitz internals
- Con: Preview is a separate OS window, not embedded in the UI

## Chosen: Blitz's `CustomPaintSource` API

A `<canvas>` element in the Dioxus HTML tree, backed by a `CustomPaintSource` implementation that renders into a Vello-registered texture.

- The `OutputWindow` infrastructure is kept intact for future projector output windows, just not created at startup

### Device sharing

The Runtime must use **the same wgpu device as Vello** so textures are compatible. `CustomPaintSource::resume()` provides Vello's `DeviceHandle`; we pass its device/queue/adapter to `Runtime::new_from_existing()`.

This changes initialization order: the Runtime is created in `resume()` (when Vello's device is ready), not in `can_create_surfaces()`. The `RUNTIME` OnceLock is set at that point.

### Blit indirection

We can't give Vello an owned `wgpu::Texture` from the Runtime because it stores output in `PooledTexture` (Arc-wrapped). Instead we create our own `Rgba8Unorm` textures, blit from the runtime output via `TextureBlitter`, and register those with Vello. Double-buffered to avoid Vello reading a texture we're writing to.

### `FLOAT32_FILTERABLE` feature

The Vello renderer must request `wgpu::Features::FLOAT32_FILTERABLE` because ISF shaders may use `Rgba32Float` textures.
