# Per-Pass Texture Binding (Rejected)

*2026 March 4*

## Context

After implementing bind group packing (2 groups instead of 1-per-resource), all ISF shaders work correctly. We investigated whether using naga to detect which textures each pass actually uses - and only binding those - would be worthwhile.

## Decision

**Don't do it.** Bind all textures to every pass, even unused ones.

## Why Not

### The switch-statement problem makes naga reflection insufficient

`IMG_NORM_PIXEL` / `IMG_PIXEL` / `IMG_SIZE` are compiled as switch statements covering ALL textures. Even if pass 0 only calls `IMG_NORM_PIXEL(inputImage, uv)`, the naga Module shows references to every texture global through the switch cases. You'd need constant-folding / dead-branch elimination, which naga doesn't provide.

### Alternatives considered and rejected

- **ISF-level text analysis** (regex for buffer names in source): simpler but fragile (catches comments, misses indirect references)
- **Per-pass shader codegen** (generate different GLSL per pass with only used textures): would work but requires per-pass bind group layouts, per-pass pipelines, binding renumbering, and a significant refactor of `ShaderCodeBuilder` and `compile_passes`

### The benefit is negligible

An unused texture binding costs:
- 1 texture view (just a handle, no data copy)
- 1 sampler (cheap; should be cached anyway)
- 1 size buffer (8 bytes)

It does NOT cost extra GPU memory (same Arc reference) or extra GPU computation (texture is never sampled).

ISF shaders rarely have more than 3-4 named buffers or inputs. Even Bloom (10 passes) only has ~2-3 named buffers.
