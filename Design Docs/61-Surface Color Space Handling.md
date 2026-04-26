# Surface Color Space Handling

*2026-04-06*

## Problem

Shaders output sRGB values into `Rgba8Unorm` textures (no hardware encoding/decoding). On Windows, surfaces are typically `Bgra8UnormSrgb`, which causes wgpu to apply an automatic linear→sRGB encoding on write. Since the data is already sRGB, this double-encodes it, making the output too bright.

## Solution

Two-pronged approach:

1. **Prefer a non-sRGB surface format** — `prefer_non_srgb_surface_format()` picks the first non-sRGB format from the adapter's supported list. When the surface is non-sRGB (e.g. `Bgra8Unorm`), sRGB values pass through unchanged with zero overhead.

2. **Fallback sRGB→linear conversion in the blit shader** — `TextureBlitter` stores an optional second pipeline using the `fs_main_srgb_to_linear` entry point, created only when the destination format is sRGB. The caller passes `src_is_srgb: bool` at `blit()` time to select the correct pipeline. The sRGB→linear conversion in the shader cancels out the hardware's linear→sRGB encoding, preserving the original values.

## Alternatives considered

### Just pick non-sRGB surface and error if unavailable

Simpler, no shader changes needed. But the Vulkan spec only guarantees *either* `B8G8R8A8_UNORM` or `B8G8R8A8_SRGB` in `SRGB_NONLINEAR` color space, not necessarily both. So a non-sRGB format is not guaranteed to exist on all platforms.

### Conversion controlled by uniform buffer

A single pipeline with a `u32` uniform to toggle conversion at draw time. Avoids storing two pipelines but adds bind group complexity (extra layout, buffer creation/management). More moving parts for negligible benefit.

### Conversion controlled by push constants / immediates

Would avoid the bind group, but requires `Features::IMMEDIATES` which isn't enabled and may not be available everywhere.

### Full color space infrastructure (ColorSpace on descriptors, ImageData tracking)

Would add `output_color_space` to `RtnRenderPassDesc`, move `ColorSpace` to `runtime_desc`, and have the blit shader auto-detect based on `ImageData::color_space()`. Deferred because the current codebase is ISF-only and all ISF shaders output sRGB — no need for per-node tracking yet.

## Design details

### `src_is_srgb` is a blit-time parameter, not a construction-time parameter

The same `TextureBlitter` instance may blit different sources (some sRGB, some linear) over its lifetime. Making it a `blit()` parameter keeps the blitter reusable.

### The second pipeline is only created when needed

If the destination format is non-sRGB, `srgb_to_linear_pipeline` is `None` — no wasted GPU resources. If `src_is_srgb` is true but the pipeline is `None`, it falls back to the normal pipeline (correct behavior: non-sRGB dest doesn't need conversion).

## Future work

- **Per-node color space tracking**: when we add nodes that work in linear space, `RtnRenderPassDesc` should carry a `ColorSpace` field so the runtime can tag `ImageData` correctly and the blit can auto-detect instead of relying on a hardcoded `true`.
- **The `ColorSpace` enum currently lives in `runtime::image_data`**: it should eventually move to `runtime_desc` so the compiler can set it on descriptors.
- **Loaded images**: they use `Rgba8UnormSrgb` which hardware-decodes to linear on read. If ISF shaders expect sRGB inputs, this is incorrect — but that's a separate issue from surface display.
