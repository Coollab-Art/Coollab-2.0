# ISF Vertex Shader Support

## Context

ISF supports optional custom vertex shaders (`.vs` files) that compute varyings for the fragment shader. ~37 vertex shaders exist in the official VDVX collection. Most compute texture coordinate offsets (for blur, edge detection), 2 modify vertex positions (3D Rotation, Vertex Manipulator). Before this change, the runtime hardcoded a WGSL fullscreen triangle vertex shader and the compiler only produced fragment shaders.

## Key Decisions

### Compiler generates both shaders (not runtime)

Previously the runtime owned a hardcoded WGSL fullscreen triangle vertex shader. We moved vertex shader responsibility to the compiler: it always generates both vertex and fragment shaders. This is cleaner because:
- The compiler already handles all GLSL processing (naga translation, ISF-specific code generation)
- Custom vertex shaders need the same shared preamble as fragment shaders (UBO declarations, texture bindings, ISF helpers)
- The runtime stays simple: it just receives two shader modules and creates a pipeline

### File convention: `.fs` + `.vs` (not `.isf`)

ISF convention uses `.fs` (fragment) + `.vs` (vertex). Renamed all `.isf` files to `.fs` for ecosystem compatibility. The `.vs` file is discovered by replacing the `.fs` extension with `.vs` on the same base name.

### Default vertex shader: fullscreen triangle (3 vertices)

For shaders without a custom `.vs` file, the compiler generates a minimal vertex shader using the [single-triangle fullscreen trick](https://stackoverflow.com/a/59739538) (3 vertices, no vertex buffer). It only outputs `isf_FragNormCoord` as a varying.

### Custom vertex shaders: fullscreen quad (6 vertices)

Custom vertex shaders use 6 vertices (2 triangles) instead of 3, because ISF vertex shaders expect to run once per "real" vertex. The compiler injects `isf_vertShaderInit()` which the user's `.vs` code must call to set up `gl_Position` and `isf_FragNormCoord`. The user code then adds its own varyings.

> We CAN keep the bufferless approach, but there's a subtle issue with the single-triangle trick: our 3 vertex positions are (-1,-1), (3,-1), (-1,3), so two vertices have UVs of (2,0) and (0,2) — outside [0,1]. The custom vertex shader computes varyings at these extreme positions, and they get interpolated through the clipped region. For nonlinear operations (like polar coordinate rotation), this produces slightly different interpolation than a proper quad where all corners are in [0,1].

### `isf_FragNormCoord` as a varying (not a `#define`)

Previously `isf_FragNormCoord` was `#define isf_FragNormCoord (gl_FragCoord.xy / RENDERSIZE)`. Now it's a real varying (`layout(location = 0)`) passed from vertex to fragment shader. This is required for custom vertex shaders to work, and also slightly more efficient (computed per-vertex, interpolated, instead of per-fragment division).

### OpenGL -> Vulkan GLSL compat via text replacement (not `#define`)

naga's preprocessor chokes on GLSL built-in tokens as `#define` replacements (e.g. `#define texture2D texture` causes "Not implemented: variable qualifier"). So we use Rust-side text replacement functions (`opengl_to_vulkan_compat`, `opengl_to_vulkan_compat_vertex`) with word-boundary-aware `replace_keyword()`. Replacements include:
- `texture2D` -> `texture`
- `texture2DRect` -> `texture`
- `gl_VertexID` -> `gl_VertexIndex`
- `gl_InstanceID` -> `gl_InstanceIndex`

### `varying` keyword handling via text replacement

ISF shaders use the old GLSL `varying` keyword with `#if __VERSION__ <= 120` guards. We:
1. Define `__VERSION__` = 450 via naga defines so the `#else` (modern) branch is taken
2. Apply `replace_keyword("varying", "in")` for fragment, `replace_keyword("varying", "out")` for vertex

### Explicit location assignment for all varyings

naga auto-assigns location 0 to all varyings, causing conflicts. `assign_varying_locations()` handles both:
- **Scalar varyings** (`in vec2 left_coord;`): prepends `layout(location = N)`
- **Array varyings** (`in vec2 texOffsets[5];`): flattens into individual variables (`texOffsets_0`, `texOffsets_1`, ...) with explicit locations, and rewrites array accesses. This is needed because naga doesn't support array varyings.

Location 0 is reserved for `isf_FragNormCoord`; user varyings start at location 1. Duplicate declarations (from `#if`/`#else` branches) get the same locations.

### Detecting fragment shaders that need a `.vs` file

`has_varying_declarations()` checks for both `varying` keyword (old GLSL) and `in <type> <name>;` declarations (modern GLSL). If found without a corresponding `.vs` file, the compiler returns a clear error instead of letting naga fail cryptically.

### `make_render_pipeline` returns `Result`

wgpu panics on validation errors (e.g. exceeding `max_bind_groups`). We added upfront validation (bind group count check) and changed `make_render_pipeline` to return `Result`, which propagates cleanly through `RtnRenderPass::new()`.

### `gl_Position` is write-only in Vulkan/WGSL

ISF vertex shaders (e.g. 3D Rotate, Vertex Manipulator) read `gl_Position` after `isf_vertShaderInit()` sets it. This works in OpenGL but not in Vulkan/WGSL where `gl_Position` is write-only.

**Fix**: The compiler redirects all `gl_Position` usage in user code to a readable intermediary:
1. `CUSTOM_VERTEX_HEADER` declares `vec4 _isf_gl_Position;` and `isf_vertShaderInit()` writes to it instead of `gl_Position`
2. `replace_keyword("gl_Position", "_isf_gl_Position")` on user's vertex code
3. `replace_keyword("main", "_isf_user_main")` renames user's entry point
4. A wrapper `void main() { _isf_user_main(); gl_Position = _isf_gl_Position; }` is appended

This way `gl_Position` is only ever written (by the wrapper), never read. The user code reads/writes the intermediary freely.

### ISF image sampling: all coordinates are normalized

The ISF spec distinguishes "pixel-based" (`IMG_PIXEL`, `IMG_THIS_PIXEL`) from "normalized" (`IMG_NORM_PIXEL`, `IMG_NORM_THIS_PIXEL`) lookups. This distinction only mattered in OpenGL with texture rectangles (which use pixel coordinates natively). In wgpu, all textures use normalized [0,1] coordinates, so:

- `IMG_PIXEL(name, coord)` divides `coord` by `RENDERSIZE` (not by the texture's own size) then samples
- `IMG_NORM_PIXEL(name, coord)` samples directly at `coord`
- `IMG_THIS_PIXEL(name)`, `IMG_NORM_THIS_PIXEL(name)`, `IMG_THIS_NORM_PIXEL(name)` are all equivalent: they expand to `IMG_NORM_PIXEL(name, isf_FragNormCoord)`

All `*THIS_PIXEL` macros use the `isf_FragNormCoord` varying (not `gl_FragCoord`), matching the reference ISF implementation (VVISFKit). This is essential for custom vertex shaders (3D Rotate, Vertex Manipulator) where the texture must follow vertex transformations.

Confirmed by testing against the reference ISF editor (https://editor.isf.video/shaders/new): `IMG_THIS_PIXEL(img)` and `IMG_PIXEL(img, gl_FragCoord.xy)` produce the same result, and both match `IMG_NORM_PIXEL(img, isf_FragNormCoord)`.

**Why not `gl_FragCoord`**: `gl_FragCoord` is screen-space and doesn't follow vertex transformations. It also requires the Y-flip hack (`RENDERSIZE.y - gl_FragCoord.y`) re-evaluated on every use. The varying is both correct for vertex shaders and more efficient.

**Why `RENDERSIZE` not texture size**: In OpenGL, `IMG_PIXEL` divided by the texture's own pixel size because texture rectangles use pixel coordinates. In wgpu (normalized coords only), dividing by texture size would give wrong results when texture size differs from RENDERSIZE (e.g., half-res persistent buffers). Dividing by RENDERSIZE makes `IMG_PIXEL(img, gl_FragCoord.xy)` equivalent to `IMG_NORM_PIXEL(img, isf_FragNormCoord)`, matching the reference implementation.

## Notes for Later

- **Hot-reload for `.vs` files**: Currently only `.fs` files are watched. When a `.vs` changes, the user must also touch the `.fs` to trigger recompilation
- **Vertex shader testing**: 3D Rotate and Vertex Manipulator added as test nodes. Bloom.vs, Edges.vs, Sharpen Luminance.vs, Soft Blur.vs, Multi Pass Gaussian Blur.vs downloaded from VDVX ISF-Files repo. All compile successfully. `gl_Position` workaround applied but visual testing of position-modifying shaders not yet confirmed
- **Y-flip consistency**: `isf_FragNormCoord` currently has Vulkan Y convention (y=0 at top). `IMG_THIS_PIXEL` now uses the varying instead of `gl_FragCoord`, so the Y-flip hack is no longer involved in texture sampling. The remaining `gl_FragCoord` Y-flip hack is only used for standalone `gl_FragCoord` references in user code
