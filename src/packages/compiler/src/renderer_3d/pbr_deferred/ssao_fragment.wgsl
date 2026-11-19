@group(0) @binding(0) var t_world_position: texture_2d<f32>;
@group(0) @binding(1) var s_world_position: sampler;
@group(0) @binding(2) var t_normal: texture_2d<f32>;
@group(0) @binding(3) var s_normal: sampler;
// Above 0 wherever a surface was drawn: the G-buffer's coverage.
@group(0) @binding(5) var t_occlusion: texture_2d<f32>;

struct SsaoUniforms {
    view_proj: mat4x4<f32>,
    eye_pos: vec3<f32>,
    radius: f32,
    bias: f32,
    intensity: f32,
    kernel_size: u32,
}
@group(0) @binding(4) var<uniform> uniforms: SsaoUniforms;

// {SSAO_KERNEL}

// {SSAO_NOISE}

@fragment
fn main(@location(0) uv: vec2<f32>, @builtin(position) pos: vec4<f32>) -> @location(0) f32 {
    let normal = textureSample(t_normal, s_normal, uv).xyz;

    // Background check
    if (length(normal) < 0.1) {
        return 1.0;
    }

    let world_pos = textureSample(t_world_position, s_world_position, uv).xyz;

    // 4x4 Tiling noise rotation vector
    let noise_x = u32(pos.x) % 4u;
    let noise_y = u32(pos.y) % 4u;
    let noise_idx = noise_y * 4u + noise_x;
    let random_vec = normalize(vec3<f32>(noise[noise_idx], 0.0));

    // Gram-Schmidt
    let tangent = normalize(random_vec - normal * dot(random_vec, normal));
    let bitangent = cross(normal, tangent);
    let tbn = mat3x3<f32>(tangent, bitangent, normal);

    var occlusion = 0.0;
    
    for (var i = 0u; i < uniforms.kernel_size; i++) {
        let sample_dir = tbn * kernel[i];
        let sample_pos = world_pos + sample_dir * uniforms.radius;

        var offset = uniforms.view_proj * vec4<f32>(sample_pos, 1.0);
        offset = offset / offset.w;
        let sample_uv = vec2<f32>(offset.x * 0.5 + 0.5, 0.5 - offset.y * 0.5);

        let sampled_wp = textureSample(t_world_position, s_world_position, sample_uv);
        let sampled_coverage = textureSample(t_occlusion, s_world_position, sample_uv).r;
        
        if (sampled_coverage > 0.0) {
            let sample_dist = length(sample_pos - uniforms.eye_pos);
            let geom_dist = length(sampled_wp.xyz - uniforms.eye_pos);
            
            // Range check to prevent artifacts at edges
            let range_check = smoothstep(0.0, 1.0, uniforms.radius / abs(sample_dist - geom_dist));
            
            if (geom_dist < sample_dist - uniforms.bias) {
                occlusion += 1.0 * range_check;
            }
        }
    }

    occlusion = 1.0 - (occlusion / f32(uniforms.kernel_size)) * uniforms.intensity;
    // Clamp to [0, 1]
    occlusion = clamp(occlusion, 0.0, 1.0);
    
    return occlusion;
}
