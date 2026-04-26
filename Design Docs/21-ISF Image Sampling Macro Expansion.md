# ISF Image Sampling: Rust-side Macro Expansion

*2026-03-06*

## Problem

ISF images were compiled as `const int imageName = N;` with switch-based GLSL functions (`IMG_NORM_PIXEL(int, vec2)`, `IMG_PIXEL(int, vec2)`, `IMG_SIZE(int)`). This had two problems:

1. Community shaders (especially Shadertoy ports) use `texture(imageName, uv)` directly, which fails because `texture()` expects a `sampler2D`, not an `int`
2. The switch has runtime overhead, and it diverges from the official ISF implementation

## Official ISF Implementation (VVISFKit)

We investigated the official ISF implementation (`ISFDoc.cpp` in [mrRay/VVISF-GL](https://github.com/mrRay/vvisf-gl)). It uses **host-side C++ string find-and-replace**, not int-based runtime dispatch:

- `IMG_PIXEL(img, coord)` -> `VVSAMPLER_2DBYPIXEL(img, _img_imgRect, _img_imgSize, _img_flip, coord)`
- `IMG_THIS_PIXEL(img)` -> `texture(img, _img_texCoord)`
- `IMG_SIZE(img)` -> `(_img_imgSize.xy)`

Image names resolve to actual `sampler2D` uniforms. Ternary image selection (`IMG_THIS_PIXEL(cond ? texA : texB)`) was never supported because the expansion is string-based and GLSL doesn't allow ternary on opaque sampler types.

## Alternatives Considered

### 1. Keep int+switch, add `texture(imageName)` -> `IMG_NORM_PIXEL(imageName)` text replacement

- Pro: Minimal change, only touches the `texture()` call case
- Con: Keeps the unnatural int+switch approach; `IMG_SIZE` still takes an int; switch overhead remains; diverges from official implementation

### 2. Pure inline Rust-side expansion (no helper functions)

Each `IMG_NORM_PIXEL(img, coord)` gets inlined to `texture(sampler2D(imgCoollabTexture, imgCoollabSampler), vec2((coord).x, 1.0 - (coord).y))`.

- Pro: No generated functions at all
- Con: Coordinate expression is evaluated twice (once for `.x`, once for `.y`). Unlikely to be expensive in practice, but wasteful

### 3. Per-image helper functions + Rust-side expansion (chosen)

Generate per-image GLSL functions (`_coollab_img_norm_pixel_img(vec2 coord)`, `_coollab_img_pixel_img(vec2 coord)`), then expand ISF calls to invoke these.

- Pro: Single evaluation of coordinate expression; no switch overhead; matches official implementation's approach; naturally supports `texture(imageName, uv)` calls; cleaner generated GLSL
- Con: Ternary image selection no longer works (but it never worked in the official implementation either)

**Update:** Direct `texture2D`/`texture` calls are no longer expanded to per-image helpers. They are now handled by sampler aliases + inline Y-flip, which also supports indirect sampler2D usage through function parameters. Per-image helpers are still used for ISF-specific functions (`IMG_NORM_PIXEL` etc.) and `texture2DRect`. See `42-Sampler Alias and Inline Y-Flip.md`.

## `_imageName_imgRect` Support

The ISF spec provides `_imageName_imgRect` as a `vec4` where `.xy` is the image origin (always `0, 0`) and `.zw` is the image size. Some community shaders use this directly instead of `IMG_SIZE()`, e.g. `radial_replicate.fs`.

### Alternatives Considered

1. **Generate a GLSL variable declaration** (`vec4 _img_imgRect = vec4(0.0, 0.0, imgCoollabSize);`) — would require new `ShaderCodeBuilder` fields, changes to `add_texture_2d`, `shared_preamble`, and wrapper `main()`.
2. **Text replacement via `replace_keyword`** (chosen) — `_img_imgRect` is replaced with `vec4(0.0, 0.0, imgCoollabSize)`. Works for all swizzle patterns (`.zw`, `.z`, `.w`, `.xy`, bare). ~5 lines of code, no new struct fields.
