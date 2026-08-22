struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) tangent: vec3<f32>,
    @location(3) bitangent: vec3<f32>,
    @location(4) world_position: vec4<f32>,
};

struct MaterialUniforms {
    base_color: vec4<f32>,
    emissive: vec4<f32>,
    metallic: f32,
    roughness: f32,
    flags: u32,
    alpha_cutoff: f32,
    occlusion_strength: f32,
};

struct Camera {
    view_proj: mat4x4<f32>,
    eye_pos: vec3<f32>,
};

@group(0) @binding(0) var<uniform> material: MaterialUniforms;
@group(0) @binding(1) var t_base_color: texture_2d<f32>;
@group(0) @binding(2) var s_base_color: sampler;
@group(0) @binding(5) var t_metallic_roughness: texture_2d<f32>;
@group(0) @binding(6) var s_metallic_roughness: sampler;
@group(0) @binding(7) var t_normal: texture_2d<f32>;
@group(0) @binding(8) var s_normal: sampler;
@group(0) @binding(9) var t_emissive: texture_2d<f32>;
@group(0) @binding(10) var s_emissive: sampler;
@group(0) @binding(11) var t_occlusion: texture_2d<f32>;
@group(0) @binding(12) var s_occlusion: sampler;

// We match gbuffer_vertex.wgsl for the camera
@group(1) @binding(0) var<uniform> camera: Camera;

// {LIGHT_BINDINGS}

@group(2) @binding(0) var t_irradiance: texture_2d<f32>;
@group(2) @binding(1) var s_irradiance: sampler;
@group(2) @binding(2) var t_prefiltered_0: texture_2d<f32>;
@group(2) @binding(3) var t_prefiltered_1: texture_2d<f32>;
@group(2) @binding(4) var t_prefiltered_2: texture_2d<f32>;
@group(2) @binding(5) var t_prefiltered_3: texture_2d<f32>;
@group(2) @binding(6) var t_prefiltered_4: texture_2d<f32>;
@group(2) @binding(7) var s_prefiltered: sampler;
@group(2) @binding(8) var t_brdf_lut: texture_2d<f32>;
@group(2) @binding(9) var s_brdf_lut: sampler;
@group(2) @binding(10) var t_ao: texture_2d<f32>;
@group(2) @binding(11) var s_ao: sampler;

fn sample_prefiltered(uv: vec2<f32>, roughness: f32) -> vec3<f32> {
    let r_scaled = clamp(roughness, 0.0, 1.0) * 4.0;
    let idx = i32(floor(r_scaled));
    let frac = r_scaled - f32(idx);
    
    var c0 = vec3<f32>(0.0);
    var c1 = vec3<f32>(0.0);
    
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

fn srgb_to_linear(srgb: vec3<f32>) -> vec3<f32> {
    return pow(srgb, vec3<f32>(2.2));
}

@fragment
fn main(
    in: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> @location(0) vec4<f32> {
    let bc_raw = textureSample(t_base_color, s_base_color, in.uv);
    let bc_tex = vec4<f32>(srgb_to_linear(bc_raw.rgb), bc_raw.a);
    let mr_tex = textureSample(t_metallic_roughness, s_metallic_roughness, in.uv);
    let nm_tex = textureSample(t_normal, s_normal, in.uv);
    let em_raw = textureSample(t_emissive, s_emissive, in.uv);
    let em_tex = vec4<f32>(srgb_to_linear(em_raw.rgb), em_raw.a);

    var albedo_alpha = material.base_color.a * bc_tex.a;
    let is_masked = (material.flags & 2u) != 0u;
    if is_masked && albedo_alpha < material.alpha_cutoff {
        discard;
    }

    var t = normalize(in.tangent);
    var b = normalize(in.bitangent);
    var n = normalize(in.normal);
    if !is_front {
        t = -t;
        b = -b;
        n = -n;
    }
    
    let tbn = mat3x3<f32>(t, b, n);
    let mapped_normal = normalize(tbn * (nm_tex.xyz * 2.0 - 1.0));

    let raw_albedo = material.base_color.rgb * bc_tex.rgb;
    let metallic = material.metallic * mr_tex.b;
    let F0 = mix(vec3<f32>(0.04), raw_albedo, metallic);
    
    let has_transmission = (material.flags & 4u) != 0u;
    if has_transmission {
        let luminance = dot(raw_albedo, vec3<f32>(0.2126, 0.7152, 0.0722));
        albedo_alpha = 1.0 - luminance;
    }
    
    let albedo = raw_albedo * albedo_alpha;
    let roughness = max(material.roughness * mr_tex.g, 0.04);
    let emissive = material.emissive.rgb * em_tex.rgb * albedo_alpha;

    let world_pos = in.world_position.xyz;
    let V = normalize(camera.eye_pos - world_pos);
    let NdotV = max(dot(mapped_normal, V), 0.0);

    var Lo = vec3<f32>(0.0);
    
    // {LIGHT_EVALUATION}
    
    // Image-Based Lighting (IBL)
    let uv_n = directionToEquirectangularUV(mapped_normal);
    let irradiance = textureSampleLevel(t_irradiance, s_irradiance, uv_n, 0.0).rgb;
    
    let F_ibl = fresnelSchlickRoughness(NdotV, F0, roughness);
    let kD_ibl = (vec3<f32>(1.0) - F_ibl) * (1.0 - metallic);
    let diffuse_ibl = kD_ibl * irradiance * albedo;
    
    let R = reflect(-V, mapped_normal);
    let uv_r = directionToEquirectangularUV(R);
    let prefiltered_color = sample_prefiltered(uv_r, roughness);
    let env_brdf = textureSampleLevel(t_brdf_lut, s_brdf_lut, vec2<f32>(NdotV, roughness), 0.0).rg;
    let specular_ibl = prefiltered_color * (F0 * env_brdf.x + env_brdf.y);
    
    let tc = vec2<i32>(in.clip_position.xy);
    let ssao_val = textureLoad(t_ao, tc, 0).r;
    let occ_val = textureSample(t_occlusion, s_occlusion, in.uv).r;
    let baked_ao = mix(1.0, occ_val, material.occlusion_strength);
    let ao_val = ssao_val * baked_ao;
    
    let spec_occlusion = saturate(pow(NdotV + ao_val, exp2(-16.0 * roughness - 1.0)) - 1.0 + ao_val);
    let ambient = diffuse_ibl * ao_val + specular_ibl * spec_occlusion;
    let linear_color = Lo + ambient + emissive;
    
    let is_unlit = (material.flags & 1u) != 0u;
    if is_unlit {
        return vec4<f32>(albedo, albedo_alpha);
    }
    
    return vec4<f32>(linear_color, albedo_alpha);
}
