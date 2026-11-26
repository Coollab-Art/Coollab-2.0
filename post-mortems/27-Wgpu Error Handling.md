# Wgpu Error Handling

*2026 March 8*

## Problem

When a shader fails to compile at the GPU driver level (e.g., NVIDIA NVVM compilation failure), the app panics. This happens because wgpu's `create_render_pipeline()` and `create_shader_module()` don't return `Result` - they return potentially "invalid" objects and report errors asynchronously. The default uncaptured error handler in wgpu **panics** (see `wgpu_core.rs` `default_error_handler()`).

The crash sequence:
1. NVIDIA driver fails to compile shader (NVVM compilation failure)
2. wgpu logs warnings but returns an "invalid" pipeline object (no Rust error)
3. `make_render_pipeline()` returns `Ok(invalid_pipeline)`
4. During `update()`, downstream buffer operations hit the invalid device state
5. Default uncaptured error handler panics

## Solution: Three Layers of Defense + Auto-Recovery

### 1. Error scopes around pipeline creation

wgpu error scopes (`push_error_scope` / `pop_error_scope`) capture errors before they reach the uncaptured handler. We wrap all GPU resource creation in `make_render_pipeline()` with a validation error scope.

This is the primary fix - it turns a panic into a `Result::Err` that propagates through the existing error chain: `RtnRenderPass::new()` -> `RuntimeGraph::new()` -> `set_runtime_graph()` -> UI `LogMessage`.

Resource creation is not the only thing that needs a scope: wgpu defers *render-pass* validation (draw calls, bind-group compatibility, vertex-buffer limits) to `CommandEncoder::finish()`, so a scope around a render pass catches nothing. `WgpuContext::submit()` wraps the finish+submit flush for that reason - see `150-Encoder Submit Error Scope.md`.

### 2. Custom uncaptured error handler

~~Replace wgpu's default panic handler with `tracing::error!`.~~ Replace wgpu's default panic handler with one that *stores* the message, which `Executor::render` picks up via `take_uncaptured_error()` and returns as an `Err` (packages must not report errors through `tracing` - see `guidelines/GENERAL.md`). This is a safety net for any wgpu errors not wrapped in explicit error scopes. Note the store is a single `Option<String>`, so a second error overwrites the first - one more reason to scope errors at their source.

### 3. Device lost callback + auto-recovery

`device.set_device_lost_callback()` stores the error message on `WgpuContext`. On the next `render()`, the runtime detects this and calls `recover_from_device_loss()` (see `32-Device Loss Check in render().md`):

1. `WgpuContext::recreate_device()` requests a new device+queue from the existing adapter (adapter and surface survive device loss), sets up error handlers on the new device reusing the same `device_is_lost` Arc, resets the flag, and reconfigures the surface.
2. All GPU state is cleared: window output, texture pool, node caches, image library, resource store, mipmap generator.
3. The runtime graph is replaced with an empty graph (`output_node_id = None`).
4. The runtime idles until the user selects a new shader, which triggers `set_runtime_graph()`.

The error handler setup is extracted into `setup_device_error_handlers()` to avoid duplication between `new()` and `recreate_device()`. Same for `device_descriptor()`.

## Why not add more naga validation at the compiler level?

We considered adding extra naga checks before creating `RtnRenderPassDesc`. However, `glsl_to_naga_module()` already validates with `ValidationFlags::all()` and ~~`Capabilities::all()`~~ every capability but one (`304-Naga Pointer Arguments.md`). The shaders that crash are ones that pass naga validation but fail at the GPU driver level (driver bugs, unsupported SPIR-V patterns). ~~Naga can't catch these.~~ Naga can't catch those - but it can catch IR that wgpu's naga itself panics on, which `304-Naga Pointer Arguments.md` now refuses in our validator.

## Alternatives considered for device recovery

### Store RuntimeGraphDesc and auto-rebuild the graph
- Pro: seamless recovery, user doesn't need to reload
- Con: Unlikely that the same RuntimeGraphDesc would succeed the second time. This likely indicates a bug somewhere that needs fixing by the devs.
- Con: `RuntimeGraphDesc` doesn't derive Clone, and cloning naga modules is expensive. Would need to change the API or add Clone derives across many types in `runtime_desc`.
