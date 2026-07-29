# Deterministic Blit

*2026 July 29*

The deterministic test suite rendered differently on macOS vs Windows even for shaders that already did their own manual bilinear sampling (e.g. `fixed_render_size_norm_pixel`, max channel diff 17). The residual nondeterminism came from the runtime itself: `TextureBlitter` (used by the output-boundary resize, `OpResizeImage`, and window presentation) sampled with a hardware sampler, and GPU samplers quantize the bilinear interpolation fraction with vendor-specific precision (only ~8 fraction bits guaranteed, rounding unspecified). The blit also positioned its output with a fractional `set_viewport` (Fit letterboxing produces non-integer rects). Both were replaced: the blit shader now receives the destination rect as a uniform, maps `@builtin(position)` to source coordinates itself (discarding fragments outside the rect), and filters manually with `textureLoad` + f32 math. `MipmapGenerator`, which reused `blit.wgsl`, got its own `mipmap.wgsl` doing the same manual bilinear for the 2x downscale. All reference images were regenerated with the new pipeline.

## Alternatives considered

**Fix the runtime (chosen) vs loosening SSIM thresholds per test.** Per-case `ssim` overrides exist and would have made the failing tests pass, but the point of the deterministic suite is that renders match across platforms; masking a real source of divergence with tolerance defeats it, and feedback shaders (persistent buffers, slit_scan) amplify tiny sampler differences into unbounded drift that no threshold covers.

**Manual filtering in the shader (chosen) vs keeping the hardware sampler.** Don't "simplify" back to `textureSample` + `SamplerDescriptor` in the blitter or the mipmap generator: it looks equivalent and renders fine on any single machine, but the interpolation fraction quantization differs per GPU vendor, so cross-platform snapshots diverge. Manual `textureLoad` + `mix` is plain IEEE f32 arithmetic and matches across platforms (modulo ULP-level differences in division/log2 that sit far below 8-bit color resolution).

**Uniform-rect + fullscreen draw (chosen) vs `set_viewport`.** The viewport transform of a fractional rect and the interpolation of varyings across it are extra hardware paths with unspecified precision. Computing `uv = (frag_pos - rect.xy) / rect.zw` in the fragment shader from a uniform keeps every step in specified f32 math; fragments outside the rect are `discard`ed, preserving the old load-and-write-only-the-rect semantics.

**Uniform buffer per blit call vs wgpu immediates.** The forked wgpu supports `set_immediates`, which would avoid the per-call buffer, but immediates aren't part of standard WebGPU and the planned `player` app should compile for the web. The blit already creates a bind group per call, so one 32-byte `create_buffer_init` alongside it costs nothing that matters.

**Minification via shader-computed trilinear LOD.** The old sampler did trilinear on downscale (mip contents + `MipmapFilterMode::Linear`). The new blit reproduces this by computing the LOD in the fragment shader from `textureDimensions / rect.zw` - valid because a blit is an axis-aligned scale, so the LOD is constant over the whole rect; no derivatives or CPU-side plumbing needed. `log2`'s implementation-defined accuracy only shifts the mip blend weight by ULPs.

**Nearest now means point-sampling mip 0.** The old nearest blit picked the nearest *mip level* on downscale (prefiltered, blurry-ish). The new one always point-samples the full-res source - the standard meaning of a Nearest resize filter (crisp/pixelated), and deterministic. This visibly changed `resize_image-filter_downscale_nearest` and `resize_image_fixed` (which downscales 1280x720 to 32x24 with Nearest); their refs were regenerated deliberately, not as drift.

**Per-call filter parameter (chosen) vs per-filter pipelines.** Filtering used to be baked into the pipeline via the sampler, forcing `BlitterCache` to key on `(format, filter)`. With manual filtering the choice is just a uniform flag, so `blit()` takes the `FilterMode` per call and the cache keys on format alone - half the pipelines, no behavioral difference.
