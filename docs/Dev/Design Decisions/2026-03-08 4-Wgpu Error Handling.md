# Wgpu Error Handling

## Problem

When a shader fails to compile at the GPU driver level (e.g., NVIDIA NVVM compilation failure), the app panics. This happens because wgpu's `create_render_pipeline()` and `create_shader_module()` don't return `Result` — they return potentially "invalid" objects and report errors asynchronously. The default uncaptured error handler in wgpu **panics** (see `wgpu_core.rs` `default_error_handler()`).

The crash sequence:
1. NVIDIA driver fails to compile shader (NVVM compilation failure)
2. wgpu logs warnings but returns an "invalid" pipeline object (no Rust error)
3. `make_render_pipeline()` returns `Ok(invalid_pipeline)`
4. During `update()`, downstream buffer operations hit the invalid device state
5. Default uncaptured error handler panics

## Solution: Three Layers of Defense

### 1. Error scopes around pipeline creation

wgpu error scopes (`push_error_scope` / `pop_error_scope`) capture errors before they reach the uncaptured handler. We wrap all GPU resource creation in `make_render_pipeline()` with a validation error scope.

This is the primary fix — it turns a panic into a `Result::Err` that propagates through the existing error chain: `RtnRenderPass::new()` -> `RuntimeGraph::new()` -> `set_runtime_graph()` -> UI `LogMessage`.

### 2. Custom uncaptured error handler

Replace wgpu's default panic handler with `tracing::error!`. This is a safety net for any wgpu errors not wrapped in explicit error scopes.

### 3. Device lost callback

Set `device.set_device_lost_callback()` to flip a shared `AtomicBool`. `Runtime::update()` checks this flag and returns early (error reported once, then silent `Ok(())`). Device recovery (recreating `WgpuContext`) is left as future work.

## Why not add more naga validation at the compiler level?

We considered adding extra naga checks before creating `RtnRenderPassDesc`. However, `glsl_to_naga_module()` already validates with `ValidationFlags::all()` and `Capabilities::all()`. The shaders that crash are ones that pass naga validation but fail at the GPU driver level (driver bugs, unsupported SPIR-V patterns). Naga can't catch these.

## Future Work

- Device recovery: recreate `WgpuContext` + `Runtime` after device loss instead of requiring app restart
- Investigate specific ISF shaders that trip NVVM (e.g., SpaceIsThePlace.fs has a stray `.6;` expression statement that might confuse the NVIDIA compiler)
