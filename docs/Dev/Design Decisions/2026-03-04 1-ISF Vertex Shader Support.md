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

## Notes for Later

- **Bind group limit is 8** (wgpu hard cap). Multi-pass ISF shaders with many textures exceed this (Bloom has 8 textures + 2 UBOs = 10). Two fix ideas discussed:
  1. Use naga to analyze which textures each pass actually uses and only bind those
  2. Pack all textures into one bind group with separate bindings (set=0, binding=0/1/2 for texture A, binding=3/4/5 for texture B, etc.)
  - Option 2 is cleaner and more general
- **Hot-reload for `.vs` files**: Currently only `.fs` files are watched. When a `.vs` changes, the user must also touch the `.fs` to trigger recompilation
- **Vertex shader testing**: Bloom.vs, Edges.vs, Sharpen Luminance.vs, Soft Blur.vs, Multi Pass Gaussian Blur.vs downloaded from VDVX ISF-Files repo. All compile successfully but visual testing blocked by bind group limit for multipass shaders
