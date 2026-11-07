# Runtime - Rules and Gotchas

On-demand deep-dive for the `runtime` package (GPU objects, video, execution, output). Read before touching GPU resource creation, frame execution, blitting, or video/audio I/O. Part of the guidelines set; `GENERAL.md` holds the always-on rules.

## Preferred APIs and helpers

Reach for the project's helper instead of the raw/std one.

- Always use `ImageSize` instead of separate `width`/`height` fields
- Always use `TexturePool::acquire()` to get textures - never call `device.create_texture()` directly
- Use `FlatColorLibrary::get()` for placeholder/fallback images (e.g. transparent 1x1) - don't create `ImageData` from scratch, the library caches them
- Prefer `create_buffer_init` over `create_buffer` + `write_buffer` for first-time GPU buffer creation
- **An op reads a typed pin with `ctx.resolve(&pin)`, never by matching the `Data`/`Value` it resolved.** `resolve_value` / `resolve_data` are only for genuinely untyped `OutputPinRef` pins (`OpConvert`). A new resolver gets `#[track_caller]`, like every existing one.
- **An op holding a nested `RtFunction` (a switcher's scenes, a frame history's fallback) returns it from `live_functions` / `live_functions_mut`**, and the runtime walks it for every per-op hook (`on_before_frame`, `collect_warnings`). Never forward a hook by hand.
- **Never use wgpu pipeline auto-layout (`layout: None`)** - wgpu strips bindings the shader doesn't use, but ISF shaders declare inputs they never read and our bind groups supply them all, so auto-layout breaks them. Layouts come from naga reflection instead. See `110-Bind Groups from Shader Reflection.md` and the unused-globals gotcha in `glsl.md`
- **Wrap every wgpu resource creation in `GpuDevice::catch_errors("<what failed>", || ...)`** - `create_render_pipeline()`, `create_shader_module()`, etc. return "invalid" objects on failure and report errors asynchronously; `catch_errors` turns them into a `Result`. Never hand-roll a bare `push_error_scope`: a scope catches only its own `ErrorFilter` kind, and `catch_errors` nests one per kind. See `27-Wgpu Error Handling.md`
- **Record every GPU command into the pull's one encoder, `ctx.frame.encoder()`, and upload through `ctx.frame.write_texture`; never create an encoder or call `queue.write_*` yourself.** `FrameEncoder::flush` is the single submit point: render-pass validation is deferred to `CommandEncoder::finish()`, so an error scope around the pass itself catches nothing, and `flush` wraps `finish` in `GpuDevice::submit`'s scopes. A readback flushes early, the one mid-pull submit. See `150-Encoder Submit Error Scope.md` and `218-Keys and Pull Execution.md`.
- **A compiler or scene builder never injects a resize node to match the render size** - `Runtime::render` fits the final output to the requested `render_size` at the output boundary, so every producer may output its own size. Only the final returned image is guaranteed to equal `render_size`. See `81-Render Size at the Output Boundary.md`
  - The boundary uses `Fit` (preserve aspect ratio + letterbox), so a producer whose output is *resolution-independent* and meant to FILL the frame must already be render-size - otherwise it gets centered with transparent bars (a 1x1 uniform becomes a centered square). Give such a producer a `size` pin fed by `DtnRenderSize`. See `103-FlatColor Output Size Pin.md`.

- **A detached thread with no caller hands what goes wrong to its owner rather than logging it** (`guidelines/GENERAL.md`, "When to log"): the audio capture keeps why its stream stopped for its owner to read as a status (`AudioCapture::failure`), and the frame logs what the callback only counted.

## Gotchas

- **The wgpu we build is the crates.io one, not `src-external/wgpu`** - `src/Cargo.toml` takes only `naga` from that vendored checkout. When investigating wgpu behavior, read the registry source (`~/.cargo/registry/src/*/wgpu-core-<version>/`); a fork citation reads as authoritative when it isn't.

- **On DX12, wgpu compiles shaders with FXC unless DXC is available**, and FXC fails on the 3D renderer's shaders (`error X3511: unable to unroll loop`). Releases and Windows CI link DXC through `runtime`'s `static-dxc` feature; see `201-Cross-Platform Release Builds.md`.
- **`wgpu::Instance::default()` ignores `WGPU_BACKEND`** - only `InstanceDescriptor::from_env_or_default()` reads it, and `WgpuContext` uses the default, so setting the variable to pick a backend does nothing.
- **An operation owning an `RtFunction` makes `Send + Sync` recurse back through `Box<dyn Operation>`**, so a new `RtFunction`-owning field can exhaust `recursion_limit` with a bare `overflow evaluating the requirement NumericType: Sync` pointing at an unrelated `impl Operation`. Nothing is wrong there: raise `#![recursion_limit]` in `runtime`'s `lib.rs`.
- **On wasm, wgpu's WebGPU types are not `Send`/`Sync`** - `runtime` enables `fragile-send-sync-non-atomic-wasm`, sound only while the browser build has no threads. Turning threads on for wasm means revisiting `Operation: Send + Sync`.
- **`wgpu::Buffer::slice` panics on a zero-sized buffer**, a plain assert no error scope catches. `OpRenderPass` skips binds and draw on an empty range; don't "fix" an empty producer by padding it with a degenerate element.
- **`create_buffer_init` panics on device loss** - it maps at creation and `get_mapped_range_mut()` panics synchronously on an invalid buffer. The device-loss check in `render()` prevents it in normal flow. See `32-Device Loss Check in render().md`
- **Texture lifetime is ref-counted via the pool** - holding any clone of a `PooledTexture`/`ImageData` keeps its texture out of reuse, which is how a texture stays alive across frames (and why a view displaying a render must keep its `ImageData`). See `102-Frame History Feedback.md`
- **A `Some(layout)` pipeline-layout slot demands a bind group at draw, even an empty layout** - an absent group must be a `None` hole (see `OpRenderPipeline::link`). See `121-Render Pass Bind Group Indices.md`
- **An unconsumed vertex output is legal** - wgpu validates only the *consuming* stage's inputs, so a vertex stage may emit a varying the fragment never declares. The reverse - a fragment input the vertex stage doesn't provide - is the error.
- **A new texture write path calls `generate_mipmaps()`** - the mipmap contract on `TextureSpec` (`gpu/texture_pool.rs`). See `24-Mipmap Generation and LOD Bias.md`
- **Hardware texture samplers are nondeterministic across GPUs** - the bilinear fraction is quantized with vendor-specific precision, so the same `textureSample` differs between macOS and Windows (same for fractional viewports and varying interpolation). `TextureBlitter` and `MipmapGenerator` filter manually for that reason; ISF sampling deliberately keeps the hardware sampler. See `132-Texture Sampling and VVISF Parity.md`
