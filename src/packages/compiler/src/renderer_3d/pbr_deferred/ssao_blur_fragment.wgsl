@group(0) @binding(0) var t_ao: texture_2d<f32>;
@group(0) @binding(1) var s_ao: sampler;
@group(0) @binding(2) var t_world_position: texture_2d<f32>;
@group(0) @binding(3) var s_world_position: sampler;
@group(0) @binding(4) var t_normal: texture_2d<f32>;
@group(0) @binding(5) var s_normal: sampler;
// Above 0 wherever a surface was drawn: the G-buffer's coverage.
@group(0) @binding(6) var t_occlusion: texture_2d<f32>;

@fragment
fn main(@location(0) uv: vec2<f32>) -> @location(0) f32 {
    if (textureSample(t_occlusion, s_world_position, uv).r == 0.0) {
        return 1.0;
    }
    let center_pos = textureSample(t_world_position, s_world_position, uv).xyz;
    let center_normal = textureSample(t_normal, s_normal, uv).xyz;

    let tex_size = vec2<f32>(textureDimensions(t_ao));
    let texel_size = 1.0 / tex_size;
    
    var result = 0.0;
    var weight_sum = 0.0;
    
    for (var x = -2; x <= 2; x++) {
        for (var y = -2; y <= 2; y++) {
            let offset = vec2<f32>(f32(x), f32(y)) * texel_size;
            let sample_uv = uv + offset;
            
            if (textureSample(t_occlusion, s_world_position, sample_uv).r == 0.0) {
                continue;
            }
            let sample_pos = textureSample(t_world_position, s_world_position, sample_uv).xyz;
            let sample_normal = textureSample(t_normal, s_normal, sample_uv).xyz;
            
            let ao = textureSample(t_ao, s_ao, sample_uv).r;
            
            // Spatial weight (Gaussian approximation)
            let spatial_dist_sq = f32(x*x + y*y);
            let spatial_weight = exp(-spatial_dist_sq / 8.0);
            
            // Depth/Position weight (rejects samples on completely different surfaces)
            let pos_dist_sq = dot(sample_pos - center_pos, sample_pos - center_pos);
            let pos_weight = exp(-pos_dist_sq / 0.1);
            
            // Normal weight (rejects samples on orthogonal surfaces)
            let normal_dist = 1.0 - max(dot(center_normal, sample_normal), 0.0);
            let normal_weight = exp(-normal_dist * 10.0);
            
            let weight = spatial_weight * pos_weight * normal_weight;
            
            result += ao * weight;
            weight_sum += weight;
        }
    }
    
    if (weight_sum > 0.001) {
        result /= weight_sum;
    } else {
        result = textureSample(t_ao, s_ao, uv).r;
    }
    
    return result;
}
