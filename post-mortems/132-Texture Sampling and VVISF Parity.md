# Texture Sampling Determinism and VVISF Parity

*2026 July 29*

The test suite rendered differently on macOS vs Windows (e.g. `fixed_render_size_norm_pixel`, max channel diff 17, SSIM 0.976 - just under the 0.98 threshold). Two distinct causes, which this session initially conflated:

1. **Our sampling didn't match the reference implementation.** VVISF creates every texture with plain `GL_LINEAR` min/mag and never calls `glGenerateMipmap`, so mipmaps are never consulted and a shader's LOD bias argument is a no-op. We were sampling with mipmaps *and* 16x anisotropic filtering - nobody chose the anisotropy deliberately, and both are extra vendor-specific machinery.
2. **Hardware samplers are not bit-identical across GPUs.** The bilinear interpolation fraction is quantized with vendor-specific precision (only ~8 bits guaranteed, rounding unspecified).

Cause 1 is fixed by a sampler descriptor: `TextureSampling::Bilinear` (mag/min `Linear`, `lod_max_clamp: 0.0`, `anisotropy_clamp: 1`). Cause 2 was *attempted* with manual `texelFetch` + `mix` filtering in the generated ISF helpers, then **reverted** - see the decision record below, it was both slower and less correct. The blitter keeps its manual filtering, where it is free.

## Alternatives considered

**Hardware sampling with LOD clamped to 0 (chosen) vs manual `texelFetch` bilinear in the ISF helpers.** Manual filtering was implemented first, on the theory that determinism required it. It was wrong on both counts:

- *It broke correctness.* `game_of_life.fs` sums eight sampled 0.0/1.0 neighbours and branches on `neighborSum < 2.0` / `> 2.0` / `< 4.0` - exact integer boundaries. Manual bilinear does not round-trip `uv * size` exactly, so a texel-center sample returns `1.0 ± 1ulp` and the sum lands at `2.0000001` or `3.9999999`, crossing the boundary. A Conway-rule verifier (predict frame N+1 from frame N, clamp-to-edge neighbourhood) found **1040 rule violations across two generations (~4.2% of cells), against 0 for hardware sampling**, with the live population inflated 55%. Hardware sampling is *more* robust here precisely because quantizing the fraction to ~8 bits snaps `0.99999994` to exactly `1.0`.
- *It didn't even deliver determinism.* Because the epsilon sits exactly on a branch boundary, which side it falls on depends on the platform's division rounding - macOS still diverged at frame 50.
- *It cost performance.* Release benchmark at 1080p (interleaved runs, medians over 227 common tests): **+3.4% total render time**, with multi-tap shaders worst hit (`multi_pass_gaussian_blur` ~1.8x, `bloom`/`blur`/`feedback_mosh` 1.3-1.5x). Minifying shaders got *faster* (0.6-0.8x) since trilinear minification was gone.

So: don't reintroduce manual filtering in the ISF sampling helpers. If cross-platform drift shows up again, the cause is more likely shader-level threshold fragility than sampler precision. Full bit-exactness is unreachable anyway - GLSL and WGSL specify only *accuracy bounds* for `sin`/`cos`/`pow`/`exp`/`log`, and drivers legally contract multiply-adds differently.

The manual-filtering path is a one-function edit away: every ISF image sampling funnels through the generated `_coollab_sample_{image}` helper, kept as a single indirection point for exactly that reason.

**`TextureSampling` as its own enum (chosen) vs reusing `InterpolationFilter` vs a bool on the binding desc.** Sampler bindings and image-resize filters look like the same "Nearest vs Linear" choice but aren't: a binding also decides whether the mip chain is read, which is a property of *how the binding is used*, not a user-facing resize parameter. Adding a `Trilinear` variant to `InterpolationFilter` would have surfaced it as a `ResizeImage` node option that the GPU resize path can't honour distinctly (the blit shader already blends mips on minification regardless). A `mipmaps: bool` field on `BindingResourceDesc::Sampler` was rejected too: it can't flow through a pin, so `lower.rs` (which derives the resource kind generically from the producer's data type) would need per-entry static metadata threaded through `IrnBindGroup`, breaking its uniform name-only entry list. A separate `TextureSampling { Nearest, Bilinear, Trilinear }` enum with its own `Dty` keeps everything in pins and lowering generic.

**Per-binding sampling (chosen) vs one global rule.** `SamplerCache` is shared between the ISF compiler and the 3D renderer, so clamping the LOD globally stripped mipmap antialiasing from minified 3D textures (caught by `bind_group_texture-irgraph-renderer_3d`). Mip-0 sampling is an *ISF fidelity* requirement, not a runtime-wide one: ISF passes ask for `Bilinear`, textured 3D geometry asks for `Trilinear`, and a 1:1 G-buffer resolve asks for `Bilinear` because it never minifies. `24-Mipmap Generation and LOD Bias.md`'s "always generate mipmaps" decision still holds - the textures still have their mip chains, ISF bindings just don't read them.

**Deterministic blitter (kept) vs hardware sampling there too.** The blit path (output-boundary fit, `OpResizeImage`, window presentation) keeps manual `textureLoad` filtering: it's a handful of fullscreen passes per frame, so the cost is invisible, and it's what actually fixed the originally-reported `fixed_render_size_*` divergence - that one crosses the boundary blit, not shader code. `MipmapGenerator`, which reused `blit.wgsl`, got its own `mipmap.wgsl` doing the same manual bilinear for the 2x downscale.

**Uniform-rect + fullscreen draw (chosen) vs `set_viewport`.** The viewport transform of a fractional rect (Fit letterboxing produces non-integer rects) and the interpolation of varyings across it are extra hardware paths with unspecified precision. Computing `uv = (frag_pos - rect.xy) / rect.zw` in the fragment shader from a uniform keeps every step in specified f32 math; fragments outside the rect are `discard`ed, preserving the old load-and-write-only-the-rect semantics.

**Uniform buffer per blit call vs wgpu immediates.** The forked wgpu supports `set_immediates`, which would avoid the per-call buffer, but immediates aren't part of standard WebGPU and the planned `player` app should compile for the web. The blit already creates a bind group per call, so one 32-byte `create_buffer_init` alongside it costs nothing that matters.

**Blit minification via shader-computed trilinear LOD.** The old sampler did trilinear on downscale. The new blit reproduces it by computing the LOD in the fragment shader from `textureDimensions / rect.zw` - valid because a blit is an axis-aligned scale, so the LOD is constant over the whole rect; no derivatives or CPU-side plumbing needed. `log2`'s implementation-defined accuracy only shifts the mip blend weight by ULPs.

**Blit `Nearest` now means point-sampling mip 0.** The old nearest blit picked the nearest *mip level* on downscale (prefiltered, blurry-ish). The new one always point-samples the full-res source - the standard meaning of a Nearest resize filter (crisp/pixelated), and deterministic. This visibly changed `resize_image-filter_downscale_nearest` and `resize_image_fixed` (which downscales 1280x720 to 32x24 with Nearest); their refs were regenerated deliberately, not as drift.

**`BlitSettings` struct (chosen) vs positional blit arguments.** Adding the per-call filter pushed `blit()` to 8 parameters, three of which were a rect plus two easily-swapped flags. Grouping `dst_rect`/`filter`/`src_is_srgb` names them at all five call sites.

**Per-call filter parameter (chosen) vs per-filter blit pipelines.** Blit filtering used to be baked into the pipeline via the sampler, forcing `BlitterCache` to key on `(format, filter)`. With manual filtering the choice is a uniform flag, so the cache keys on format alone - half the pipelines, no behavioral difference.

## Test-shader hardening

`game_of_life.fs` now compares `neighborSum` against midpoints (1.5 / 2.5 / 3.5) instead of the integers themselves. Under hardware sampling this is a no-op (identical output, verified), so it's purely defensive - but it removes a knife-edge that any future filtering change would trip, and it matches the precedent already set in that file, whose RNG was previously rewritten to integer-only ops to avoid "boundary disagreements across GPUs". Note the upstream VIDVOX shader has the fragile form and works fine under VVISF; a shader we don't control could hit the same edge, which is a further argument for matching VVISF's sampling exactly.
