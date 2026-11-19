@group(0) @binding(0) var t_albedo: texture_2d<f32>;
@group(0) @binding(1) var t_normal: texture_2d<f32>;
@group(0) @binding(2) var s_gbuffer: sampler;

@fragment
fn main(@builtin(position) position: vec4f, @location(0) uv: vec2<f32>) -> @location(0) vec4f {
    let albedo = textureSample(t_albedo, s_gbuffer, uv);
    // A direction, which the compiler unmapped out of the target's 8 bits.
    let normal = textureSample(t_normal, s_gbuffer, uv);

    let light_dir = normalize(vec3<f32>(-0.6, 1.0, -0.4));
    let n = normalize(normal.xyz);

    let diff = max(dot(n, light_dir), 0.0);
    let diffuse = albedo.rgb * diff;

    return vec4<f32>(diffuse + albedo.rgb * 0.1, 1.0);
}
