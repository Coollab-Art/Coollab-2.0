@group(0) @binding(0) var t_albedo: texture_2d<f32>;
@group(0) @binding(1) var t_normal: texture_2d<f32>;
@group(0) @binding(2) var t_world_position: texture_2d<f32>;
@group(0) @binding(17) var t_metallic: texture_2d<f32>;
@group(0) @binding(18) var t_roughness: texture_2d<f32>;
@group(0) @binding(19) var t_occlusion: texture_2d<f32>;

struct Camera {
    eye_pos: vec3<f32>,
};
@group(0) @binding(3) var<uniform> camera: Camera;

// {LIGHT_BINDINGS}

@group(0) @binding(5) var t_irradiance: texture_2d<f32>;
@group(0) @binding(6) var s_irradiance: sampler;

@group(0) @binding(7) var t_prefiltered_0: texture_2d<f32>;
@group(0) @binding(8) var t_prefiltered_1: texture_2d<f32>;
@group(0) @binding(9) var t_prefiltered_2: texture_2d<f32>;
@group(0) @binding(10) var t_prefiltered_3: texture_2d<f32>;
@group(0) @binding(11) var t_prefiltered_4: texture_2d<f32>;
@group(0) @binding(12) var s_prefiltered: sampler;

@group(0) @binding(13) var t_brdf_lut: texture_2d<f32>;
@group(0) @binding(14) var s_brdf_lut: sampler;

@group(0) @binding(15) var t_ao: texture_2d<f32>;
@group(0) @binding(16) var s_ao: sampler;

fn sample_prefiltered(uv: vec2<f32>, roughness: f32) -> vec3<f32> {
    let r_scaled = clamp(roughness, 0.0, 1.0) * 4.0;
    let idx = i32(floor(r_scaled));
    let frac = r_scaled - f32(idx);
    
    var c0 = vec3<f32>(0.0);
    var c1 = vec3<f32>(0.0);
    
    // Sample lower level
    if (idx <= 0) {
        c0 = textureSampleLevel(t_prefiltered_0, s_prefiltered, uv, 0.0).rgb;
    } else if (idx == 1) {
        c0 = textureSampleLevel(t_prefiltered_1, s_prefiltered, uv, 0.0).rgb;
    } else if (idx == 2) {
        c0 = textureSampleLevel(t_prefiltered_2, s_prefiltered, uv, 0.0).rgb;
    } else if (idx == 3) {
        c0 = textureSampleLevel(t_prefiltered_3, s_prefiltered, uv, 0.0).rgb;
    } else {
        c0 = textureSampleLevel(t_prefiltered_4, s_prefiltered, uv, 0.0).rgb;
    }
    
    // Sample upper level
    if (idx < 0) {
        c1 = textureSampleLevel(t_prefiltered_0, s_prefiltered, uv, 0.0).rgb;
    } else if (idx == 0) {
        c1 = textureSampleLevel(t_prefiltered_1, s_prefiltered, uv, 0.0).rgb;
    } else if (idx == 1) {
        c1 = textureSampleLevel(t_prefiltered_2, s_prefiltered, uv, 0.0).rgb;
    } else if (idx == 2) {
        c1 = textureSampleLevel(t_prefiltered_3, s_prefiltered, uv, 0.0).rgb;
    } else {
        c1 = textureSampleLevel(t_prefiltered_4, s_prefiltered, uv, 0.0).rgb;
    }
    
    return mix(c0, c1, frac);
}

@fragment
fn main(@builtin(position) coord: vec4<f32>) -> @location(0) vec4<f32> {
    let tc = vec2<i32>(coord.xy);
    let albedo = textureLoad(t_albedo, tc, 0).rgb;
    let metallic = textureLoad(t_metallic, tc, 0).r;
    let normal = textureLoad(t_normal, tc, 0).xyz;
    let roughness = max(textureLoad(t_roughness, tc, 0).r, 0.04);
    let world_pos = textureLoad(t_world_position, tc, 0).xyz;
    
    // Background / empty space
    if (length(normal) < 0.1) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }

    let n = normalize(normal);
    let V = normalize(camera.eye_pos - world_pos);
    let NdotV = max(dot(n, V), 0.0);

    let F0 = mix(vec3<f32>(0.04), albedo, metallic);

    // Direct Lighting Evaluation
    var Lo = vec3<f32>(0.0);
    
    // {LIGHT_EVALUATION}
    
    // Image-Based Lighting (IBL)
    let uv_n = equirectangular_uv_from_direction(n);
    let irradiance = textureSampleLevel(t_irradiance, s_irradiance, uv_n, 0.0).rgb;
    
    let F_ibl = fresnelSchlickRoughness(NdotV, F0, roughness);
    let kD_ibl = (vec3<f32>(1.0) - F_ibl) * (1.0 - metallic);
    let diffuse_ibl = kD_ibl * irradiance * albedo;
    
    let R = reflect(-V, n);
    let uv_r = equirectangular_uv_from_direction(R);
    let prefiltered_color = sample_prefiltered(uv_r, roughness);
    let env_brdf = textureSampleLevel(t_brdf_lut, s_brdf_lut, vec2<f32>(NdotV, roughness), 0.0).rg;
    let specular_ibl = prefiltered_color * (F0 * env_brdf.x + env_brdf.y);
    
    let baked_ao = textureLoad(t_occlusion, tc, 0).r;
    let ssao_val = textureLoad(t_ao, tc, 0).r;
    let ao_val = baked_ao * ssao_val;
    
    let spec_occlusion = saturate(pow(NdotV + ao_val, exp2(-16.0 * roughness - 1.0)) - 1.0 + ao_val);
    let ambient = diffuse_ibl * ao_val + specular_ibl * spec_occlusion;
    let linear_color = Lo + ambient;
    
    // Output light, linear
    return vec4<f32>(linear_color, 1.0);
}
