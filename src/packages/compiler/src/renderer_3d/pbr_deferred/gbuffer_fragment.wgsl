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

// One target per thing the G-buffer holds, each of its own type: none is
// packed into another's channels (`TARGETS`).
struct GBufferOutput {
    @location(0) albedo: vec4<f32>,
    @location(1) metallic: f32,
    @location(2) normal: vec4<f32>,
    @location(3) roughness: f32,
    @location(4) composite: vec4<f32>, // Emissive writes directly to final
    @location(5) world_position: vec4<f32>,
    // Above 0 wherever a surface was drawn, which the SSAO passes read as
    // coverage: the target is cleared to 0.
    @location(6) occlusion: f32,
};

@fragment
fn main(
    in: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> GBufferOutput {
    var out: GBufferOutput;

    // Each texture arrives as its pass declares it (`material_texture_reads`),
    // the compiler converting it: the colours in linear light, the normal map
    // unmapped into tangent-space directions.
    let bc_tex = textureSample(t_base_color, s_base_color, in.uv);
    let mr_tex = textureSample(t_metallic_roughness, s_metallic_roughness, in.uv);
    let nm_tex = textureSample(t_normal, s_normal, in.uv);
    let em_tex = textureSample(t_emissive, s_emissive, in.uv);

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
    let mapped_normal = normalize(tbn * nm_tex.xyz);

    let is_unlit = (material.flags & 1u) != 0u;

    // The world position's fourth channel holds nothing.
    out.world_position = vec4<f32>(in.world_position.xyz, 1.0);
    if is_unlit {
        out.albedo = vec4<f32>(0.0);
        out.metallic = 0.0;
        out.normal = vec4<f32>(0.0);
        out.roughness = 0.0;

        // Linear, like the lit composite: the root encodes it.
        let linear_color = material.base_color.rgb * bc_tex.rgb;
        out.composite = vec4<f32>(linear_color, 1.0);
        out.occlusion = 1.0;
    } else {
        out.albedo = vec4<f32>(material.base_color.rgb * bc_tex.rgb, 1.0);
        out.metallic = material.metallic * mr_tex.b;
        out.normal = vec4<f32>(mapped_normal, 0.0);
        out.roughness = material.roughness * mr_tex.g;
        out.composite = vec4<f32>(material.emissive.rgb * em_tex.rgb, 1.0);

        let occ_val = textureSample(t_occlusion, s_occlusion, in.uv).r;
        let baked_occ = mix(1.0, occ_val, material.occlusion_strength);
        out.occlusion = max(baked_occ, 0.01);
    }

    return out;
}
