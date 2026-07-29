// Deterministic blit. Filtering is done manually with `textureLoad` instead of a
// hardware sampler, because GPU samplers quantize the bilinear interpolation
// fraction with vendor-specific precision (only ~8 bits are guaranteed), which
// makes renders differ across platforms. The destination rect is passed as a
// uniform and mapped from `@builtin(position)` in the fragment shader (no
// viewport, no interpolated varyings), so all coordinate math is plain IEEE f32.

struct BlitParams {
    // Destination rect in pixels of the target texture: x, y, w, h.
    rect: vec4<f32>,
    // 0 = nearest, 1 = linear.
    filter_mode: u32,
}

@group(0) @binding(0)
var source_texture: texture_2d<f32>;
@group(0) @binding(1)
var<uniform> params: BlitParams;

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    // Fullscreen triangle
    let corner = vec2<f32>(
        f32((vi << 1u) & 2u),
        f32(vi & 2u),
    );
    return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
}

fn sample_bilinear_at_level(uv: vec2<f32>, level: i32) -> vec4<f32> {
    let dims = vec2<i32>(textureDimensions(source_texture, level));
    let unnorm = uv * vec2<f32>(dims) - 0.5;
    let base = floor(unnorm);
    let frac = unnorm - base;
    let max_texel = dims - vec2<i32>(1);
    let p00 = clamp(vec2<i32>(base), vec2<i32>(0), max_texel);
    let p11 = clamp(vec2<i32>(base) + vec2<i32>(1), vec2<i32>(0), max_texel);
    let c00 = textureLoad(source_texture, p00, level);
    let c10 = textureLoad(source_texture, vec2<i32>(p11.x, p00.y), level);
    let c01 = textureLoad(source_texture, vec2<i32>(p00.x, p11.y), level);
    let c11 = textureLoad(source_texture, p11, level);
    return mix(mix(c00, c10, frac.x), mix(c01, c11, frac.x), frac.y);
}

fn sample_linear(uv: vec2<f32>) -> vec4<f32> {
    // Blits are axis-aligned scales, so the LOD is uniform over the whole rect.
    // Magnification clamps to lod 0 and reads a single mip level; minification
    // blends the two surrounding levels like trilinear filtering would.
    // (Mip contents themselves come from MipmapGenerator's hardware sampler:
    // exact for even-sized levels, tiny cross-platform diffs on odd-sized ones.)
    let src_size = vec2<f32>(textureDimensions(source_texture));
    let scale = src_size / params.rect.zw;
    let max_level = f32(textureNumLevels(source_texture) - 1u);
    let lod = clamp(log2(max(scale.x, scale.y)), 0.0, max_level);
    let level = i32(floor(lod));
    let level_frac = lod - floor(lod);
    let color = sample_bilinear_at_level(uv, level);
    if (level_frac == 0.0) {
        return color;
    }
    let coarser = sample_bilinear_at_level(uv, level + 1);
    return mix(color, coarser, level_frac);
}

fn sample_nearest(uv: vec2<f32>) -> vec4<f32> {
    let dims = vec2<i32>(textureDimensions(source_texture));
    let texel = clamp(vec2<i32>(floor(uv * vec2<f32>(dims))), vec2<i32>(0), dims - vec2<i32>(1));
    return textureLoad(source_texture, texel, 0);
}

fn blit_color(frag_coord: vec2<f32>) -> vec4<f32> {
    let uv = (frag_coord - params.rect.xy) / params.rect.zw;
    if (uv.x < 0.0 || uv.y < 0.0 || uv.x >= 1.0 || uv.y >= 1.0) {
        discard;
    }
    if (params.filter_mode == 0u) {
        return sample_nearest(uv);
    }
    return sample_linear(uv);
}

@fragment
fn fs_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    return blit_color(position.xy);
}

// sRGB->linear conversion for when source data is sRGB but the destination
// surface uses an sRGB format (which applies hardware linear->sRGB encoding).
// Converting to linear first lets the hardware encoding cancel out, preserving
// the original sRGB values. See `61-Surface Color Space Handling.md`.
fn srgb_to_linear(c: f32) -> f32 {
    if (c <= 0.04045) {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

@fragment
fn fs_main_srgb_to_linear(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let color = blit_color(position.xy);
    return vec4<f32>(
        srgb_to_linear(color.r),
        srgb_to_linear(color.g),
        srgb_to_linear(color.b),
        color.a,
    );
}
