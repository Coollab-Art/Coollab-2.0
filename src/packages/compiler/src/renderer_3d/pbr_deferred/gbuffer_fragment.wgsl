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
    ior: f32,
    thickness_factor: f32,
    attenuation_distance: f32,
    transmission_factor: f32,
    pad0: f32,
    attenuation_color: vec4<f32>,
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

struct GBufferOutput {
    @location(0) albedo_metallic: vec4<f32>,
    @location(1) normal_roughness: vec4<f32>,
    @location(2) composite: vec4<f32>, // Emissive writes directly to final
    @location(3) world_position: vec4<f32>,
};
fn srgb_to_linear(srgb: vec3<f32>) -> vec3<f32> {
    return pow(srgb, vec3<f32>(2.2));
}

@fragment
fn main(
    in: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> GBufferOutput {
    var out: GBufferOutput;
    
    let bc_raw = textureSample(t_base_color, s_base_color, in.uv);
    let bc_tex = vec4<f32>(srgb_to_linear(bc_raw.rgb), bc_raw.a);
    let mr_tex = textureSample(t_metallic_roughness, s_metallic_roughness, in.uv);
    let nm_tex = textureSample(t_normal, s_normal, in.uv);
    let em_raw = textureSample(t_emissive, s_emissive, in.uv);
    let em_tex = vec4<f32>(srgb_to_linear(em_raw.rgb), em_raw.a);

    let is_masked = (material.flags & 2u) != 0u;
    let albedo_alpha = material.base_color.a * bc_tex.a;
    if is_masked && albedo_alpha < material.alpha_cutoff {
        discard;
    }
    
    // Tangent space normal mapping
    var t = normalize(in.tangent);
    var b = normalize(in.bitangent);
    var n = normalize(in.normal);
    
    // Invert normals for back-facing fragments (double-sided lighting)
    if !is_front {
        t = -t;
        b = -b;
        n = -n;
    }
    
    let tbn = mat3x3<f32>(t, b, n);
    let mapped_normal = normalize(tbn * (nm_tex.xyz * 2.0 - 1.0));

    let is_unlit = (material.flags & 1u) != 0u;

    if is_unlit {
        out.albedo_metallic = vec4<f32>(0.0);
        out.normal_roughness = vec4<f32>(0.0);
        
        // TODO(Color) the composite is linear, and tonemapped after: an
        // unlit colour encoded here is encoded twice.
        let linear_color = material.base_color.rgb * bc_tex.rgb;
        let final_color = pow(linear_color, vec3<f32>(1.0 / 2.2));
        
        out.composite = vec4<f32>(final_color, 1.0);
        out.world_position = vec4<f32>(in.world_position.xyz, 1.0);
    } else {
        out.albedo_metallic = vec4<f32>(material.base_color.rgb * bc_tex.rgb, material.metallic * mr_tex.b);
        out.normal_roughness = vec4<f32>(mapped_normal, material.roughness * mr_tex.g);
        out.composite = vec4<f32>(material.emissive.rgb * em_tex.rgb, 1.0);
        
        let occ_val = textureSample(t_occlusion, s_occlusion, in.uv).r;
        let baked_occ = mix(1.0, occ_val, material.occlusion_strength);
        let safe_occ = max(baked_occ, 0.01);
        out.world_position = vec4<f32>(in.world_position.xyz, safe_occ);
    }
    
    return out;
}
