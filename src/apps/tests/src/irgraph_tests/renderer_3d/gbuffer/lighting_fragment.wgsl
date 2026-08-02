@group(0) @binding(0) var albedo_texture: texture_2d<f32>;
@group(0) @binding(1) var normal_texture: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

@fragment
fn main(@builtin(position) position: vec4f, @location(0) uv: vec2<f32>) -> @location(0) vec4f {
    let albedo = textureSample(albedo_texture, samp, uv);
    let normal = textureSample(normal_texture, samp, uv);

    // Simple lighting calculation for the test
    let light_dir = normalize(vec3<f32>(1.0, 1.0, 1.0));
    let n = normalize(normal.xyz * 2.0 - 1.0);

    let diff = max(dot(n, light_dir), 0.0);
    let diffuse = albedo.rgb * diff;

    return vec4<f32>(diffuse + albedo.rgb * 0.1, 1.0);
}
