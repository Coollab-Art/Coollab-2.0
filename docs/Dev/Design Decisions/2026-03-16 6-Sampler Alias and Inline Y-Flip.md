# Sampler Alias and Inline Y-Flip

## Problem

ISF shaders converted from Shadertoy sometimes pass `sampler2D` through function parameters:

```glsl
vec3 tex3D(sampler2D tex, vec3 p, vec3 n) {
    return (texture2D(tex, p.yz)*n.x + texture2D(tex, p.zx)*n.y + texture2D(tex, p.xy)*n.z).xyz;
}
// ...
vec3 objCol = tex3D(iChannel0, sp, sn);
```
(from `steel_lattice_pov.fs`)

This failed in two ways:
1. `check_unexpanded_image_calls()` flagged `texture2D(tex, ...)` as "unknown image `tex`"
2. Even without the error, `iChannel0` doesn't exist as a `sampler2D` variable -- our system declares separate `texture2D iChannel0CoollabTexture` + `sampler iChannel0CoollabSampler`

## Alternatives Considered

### 1. Just relax validation (skip the error)

Would fix the compiler error but `iChannel0` still doesn't exist as a usable `sampler2D` value, so the shader would fail at naga parsing.

### 2. Sampler aliases + inline Y-flip (chosen)

Replace standalone image name references with combined sampler constructors: `iChannel0` -> `sampler2D(iChannel0CoollabTexture, iChannel0CoollabSampler)`. Flip Y on all `texture2D`/`texture` calls using a helper function.

- Pro: Naturally handles both direct and indirect sampler usage; simpler code than per-image helper expansion for texture calls; Y-flip applies uniformly to all texture calls
- Con: Doesn't fully fix the `sampler2D`-as-function-parameter case due to a naga limitation (see below)

### 3. Monomorphize functions taking `sampler2D` parameters

Generate per-image specializations (e.g. `tex3D_iChannel0(...)`) where `texture2D(tex, ...)` is replaced with the per-image helper. Would correctly handle the full pipeline.

- Pro: Would make `steel_lattice_pov.fs` work
- Con: Complex text-level transformation (parse function signatures, extract bodies, specialize per image, replace call sites)

Not implemented yet -- may revisit if naga doesn't fix the limitation.

### 4. Switch to combined `sampler2D` uniforms

Replace the separate `texture2D` + `sampler` declarations with combined `uniform sampler2D` bindings.

- Con: wgpu API doesn't have a `BindingType::CombinedTextureSampler`; uncertain if naga splits them into separate bindings compatible with wgpu

## naga Limitation

naga doesn't support `sampler2D` as a function parameter at all ([wgpu#5256](https://github.com/gfx-rs/wgpu/issues/5256)). The `sampler2D()` constructor only works inside `texture()` calls, not as a general expression. This is valid Vulkan GLSL, so it's a naga bug.

With the chosen approach, `texture2D(sampler2D(...), coord)` works correctly (naga supports constructors inside texture calls), but `tex3D(sampler2D(...), sp, sn)` is rejected because naga can't parse `sampler2D` as a function argument.

## Y-flip Helper

`_coollab_flip_y(vec2 coord)` wraps the coordinate instead of inlining `vec2(coord.x, 1.0 - coord.y)`. This avoids double-evaluation when `coord` is a complex expression. This was the original reason per-image helper functions were chosen over inline expansion (see `ISF Image Sampling Macro Expansion.md`), and we apply the same logic here.

## Future Work

- File a PR or +1 on [wgpu#5256](https://github.com/gfx-rs/wgpu/issues/5256) to support `sampler2D` as function parameters in naga's GLSL frontend
- Once naga is fixed, `steel_lattice_pov.fs` should compile without further changes on our side
- Consider removing the per-image `_coollab_img_norm_pixel_*` helper functions if the sampler alias + Y-flip approach can fully replace them (currently kept for `IMG_NORM_PIXEL` etc. expansions and `texture2DRect` which needs image size)
