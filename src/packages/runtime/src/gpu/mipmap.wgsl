// Deterministic mip level generation: downscales the previous mip level by 2x
// with a manual bilinear filter (`textureLoad` + f32 math) instead of a hardware
// sampler, whose vendor-specific fraction quantization would make mip contents
// differ across platforms. The render target is the destination mip level, the
// bound texture is a single-mip view of the level above it.
// Each level is filtered as its steps say (`TexelConversion::flags`), as
// its type wants: a colour in linear premultiplied light, a direction
// averaged then renormalised. See
// `132-Texture Sampling and VVISF Parity.md`.

override PER_TEXEL_STEPS: u32 = 0u;
override AFTER_FILTERING_STEPS: u32 = 0u;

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
    return converted(filtered_source(uv), AFTER_FILTERING_STEPS);
}

// `filtered_source(uv)`, the source level filtered by `bilinear_filter_wgsl`, then
// `converted(texel, steps)`, written by `texel_conversion_shader`, follow, appended by
// `MipmapShader::new`.
