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

// We match gbuffer_vertex.wgsl for the camera
@group(1) @binding(0) var<uniform> camera: Camera;

// {LIGHT_BINDINGS}

@fragment
fn main(
    in: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> @location(0) vec4<f32> {
    let bc_tex = textureSample(t_base_color, s_base_color, in.uv);
    let mr_tex = textureSample(t_metallic_roughness, s_metallic_roughness, in.uv);
    let nm_tex = textureSample(t_normal, s_normal, in.uv);
    let em_tex = textureSample(t_emissive, s_emissive, in.uv);

    let albedo_alpha = material.base_color.a * bc_tex.a;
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

    let albedo = material.base_color.rgb * bc_tex.rgb;
    let metallic = material.metallic * mr_tex.b;
    let roughness = max(material.roughness * mr_tex.g, 0.04);
    let emissive = material.emissive.rgb * em_tex.rgb;

    let world_pos = in.world_position.xyz;
    let V = normalize(camera.eye_pos - world_pos);
    
    let F0 = mix(vec3<f32>(0.04), albedo, metallic);

    var Lo = vec3<f32>(0.0);
    
    // {LIGHT_EVALUATION}
    
    let ambient = vec3<f32>(0.03) * albedo;
    let linear_color = Lo + ambient + emissive;
    
    let is_unlit = (material.flags & 1u) != 0u;
    if is_unlit {
        return vec4<f32>(albedo, albedo_alpha);
    }
    
    return vec4<f32>(linear_color, albedo_alpha);
}
