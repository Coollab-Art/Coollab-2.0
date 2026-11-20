// Deterministic mip level generation: downscales the previous mip level by 2x
// with a manual bilinear filter (`textureLoad` + f32 math) instead of a hardware
// sampler, whose vendor-specific fraction quantization would make mip contents
// differ across platforms. The render target is the destination mip level, the
// bound texture is a single-mip view of the level above it.
// Each level is filtered as `CONVERSION` says (`TexelConversion::flags`), as
// its type wants: a colour in linear premultiplied light, a direction
// averaged then renormalised. See
// `132-Texture Sampling and VVISF Parity.md`.

override CONVERSION: u32 = 0u;

@group(0) @binding(0)
var source_texture: texture_2d<f32>;

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    // Fullscreen triangle
    let corner = vec2<f32>(
        f32((vi << 1u) & 2u),
        f32(vi & 2u),
    );
    return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let src_dims = vec2<i32>(textureDimensions(source_texture));
    // wgpu mip sizes halve rounding down, clamped to 1
    let dst_dims = max(src_dims / 2, vec2<i32>(1));
    let uv = position.xy / vec2<f32>(dst_dims);

    let unnorm = uv * vec2<f32>(src_dims) - 0.5;
    let base = floor(unnorm);
    let frac = unnorm - base;
    let max_texel = src_dims - vec2<i32>(1);
    let p00 = clamp(vec2<i32>(base), vec2<i32>(0), max_texel);
    let p11 = clamp(vec2<i32>(base) + vec2<i32>(1), vec2<i32>(0), max_texel);
    let c00 = per_texel(textureLoad(source_texture, p00, 0), CONVERSION, NO_TEXEL_PARAMS);
    let c10 = per_texel(textureLoad(source_texture, vec2<i32>(p11.x, p00.y), 0), CONVERSION, NO_TEXEL_PARAMS);
    let c01 = per_texel(textureLoad(source_texture, vec2<i32>(p00.x, p11.y), 0), CONVERSION, NO_TEXEL_PARAMS);
    let c11 = per_texel(textureLoad(source_texture, p11, 0), CONVERSION, NO_TEXEL_PARAMS);
    return after_filtering(mix(mix(c00, c10, frac.x), mix(c01, c11, frac.x), frac.y), CONVERSION, NO_TEXEL_PARAMS);
}

// `texel_conversion.wgsl` follows, appended by `MipmapShader::new`.
