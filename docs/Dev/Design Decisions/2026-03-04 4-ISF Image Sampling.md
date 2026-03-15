# ISF Image Sampling

## Context

The ISF spec defines several texture sampling functions: `IMG_PIXEL`, `IMG_NORM_PIXEL`, `IMG_THIS_PIXEL`, `IMG_NORM_THIS_PIXEL`, `IMG_THIS_NORM_PIXEL`, and `IMG_SIZE`. In OpenGL, ISF used two texture types with different coordinate systems:

- **`texture2DRect`** (GL_TEXTURE_RECTANGLE): Addressed with pixel coordinates (0 to width, 0 to height). Used for render pass buffers. No mipmaps, no repeat wrapping.
- **`texture2D`** (GL_TEXTURE_2D): Addressed with normalized coordinates (0.0 to 1.0). Used for imported images.

The `IMG_PIXEL`/`IMG_NORM_PIXEL` distinction existed because of this split. In wgpu, there are no rect textures -- everything uses normalized [0,1] coordinates. So we always convert to normalized coords internally.

## Key Decisions

### `IMG_PIXEL` divides by the image's own size

`IMG_PIXEL(name, coord)` converts pixel coordinates to normalized by dividing by the image's own size (`{name}CoollabSize`), matching the ISF reference implementation (VVISFKit, `VVISF_Constants.hpp`) which divides by `samplerImgSize`.

This is correct for all texture types:
- **Imported images** (e.g. 64x64 cursor.png): divides by 64x64, giving correct [0,1] range
- **Render pass buffers at RENDERSIZE**: imageSize == RENDERSIZE, so identical to dividing by RENDERSIZE
- **Half-res persistent buffers**: 1:1 pixel mapping (matching OpenGL `texture2DRect` behavior), out-of-bounds coords clamp to edge

We originally used RENDERSIZE as the divisor, which appeared correct because testing only covered render-pass-sized buffers. The bug was discovered with imported images: a 64x64 cursor on a 1920x1080 canvas produced UV = (32/1920, ...) = (0.017, ...) instead of (32/64, ...) = (0.5, ...), causing extreme blurriness.

### `IMG_NORM_PIXEL` samples directly

`IMG_NORM_PIXEL(name, coord)` passes normalized coordinates directly to the texture sampler (with a Y-flip for the OpenGL-to-wgpu coordinate convention).

### All `*THIS_PIXEL` variants use `IMG_NORM_PIXEL` with `isf_FragNormCoord`

`IMG_THIS_PIXEL(name)`, `IMG_NORM_THIS_PIXEL(name)`, and `IMG_THIS_NORM_PIXEL(name)` are all equivalent: they expand to `IMG_NORM_PIXEL(name, isf_FragNormCoord)`.

They use the `isf_FragNormCoord` varying (not `gl_FragCoord`) because:
- `gl_FragCoord` is screen-space and doesn't follow vertex transformations (breaks `3d_rotate.fs`, `vertex_manipulator.fs`)
- The varying is more efficient (computed per-vertex, interpolated, instead of per-fragment division)

**IMPORTANT: `IMG_THIS_PIXEL(name)` is NOT equivalent to `IMG_PIXEL(name, gl_FragCoord.xy)` for imported images.** Since `IMG_PIXEL` divides by the image's own size, `IMG_PIXEL(cursorImage, gl_FragCoord.xy)` on a 64x64 image with a 1920x1080 canvas gives UV = (30.0, 16.9) -- way out of bounds. They're only equivalent for render pass buffers where imageSize == RENDERSIZE. This matches the ISF reference implementation: in OpenGL, `IMG_THIS_PIXEL` used `texture2DRect` (pixel coords) for render buffers but `texture2D` with normalized coords (`isf_FragNormCoord`) for imported images. Our `IMG_THIS_PIXEL` -> `IMG_NORM_PIXEL(name, isf_FragNormCoord)` correctly handles both cases since normalized screen coords work for all texture types.

### Y-flip in sampling

ISF coordinates (`isf_FragNormCoord`, `gl_FragCoord` after Y-flip hack) are in OpenGL convention (Y=0 at bottom), but wgpu texture UV has Y=0 at top. Both `IMG_PIXEL` and `IMG_NORM_PIXEL` flip the Y coordinate:
- `IMG_NORM_PIXEL`: `vec2(coord.x, 1.0 - coord.y)`
- `IMG_PIXEL`: `vec2(coord.x, imageSize.y - coord.y) / imageSize`

See also [2026-03-06 4-ISF Y-Flip Fix for Ping-Pong Textures.md](2026-03-06%204-ISF%20Y-Flip%20Fix%20for%20Ping-Pong%20Textures.md) for the full Y-coordinate story.
