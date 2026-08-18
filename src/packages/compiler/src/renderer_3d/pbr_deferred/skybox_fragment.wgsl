struct Camera {
    inv_view_proj: mat4x4<f32>,
    eye_pos: vec3<f32>,
};

@group(0) @binding(0) var t_lit: texture_2d<f32>;
@group(0) @binding(1) var t_environment: texture_2d<f32>;
@group(0) @binding(2) var s_environment: sampler;

@group(0) @binding(3) var<uniform> camera: Camera;

struct SkyboxParams {
    render_skybox: u32,
};
@group(0) @binding(4) var<uniform> params: SkyboxParams;

const PI: f32 = 3.14159265359;

fn sample_equirectangular(v: vec3<f32>) -> vec3<f32> {
    let normalized_v = normalize(v);
    var uv = vec2<f32>(
        atan2(normalized_v.z, normalized_v.x) / (2.0 * PI) + 0.5,
        asin(normalized_v.y) / PI + 0.5
    );
    uv.y = 1.0 - uv.y;
    return textureSampleLevel(t_environment, s_environment, uv, 0.0).rgb;
}

@fragment
fn main(@location(0) uv: vec2<f32>, @builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let tc = vec2<i32>(pos.xy);
    let lit_sample = textureLoad(t_lit, tc, 0);
    
    // If geometry was rendered in the scene, keep it
    if (lit_sample.a > 0.0) {
        return lit_sample;
    }
    
    // Background / sky
    if (params.render_skybox == 0u) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    
    // Reconstruct direction from screen UV
    let ndc_x = uv.x * 2.0 - 1.0;
    let ndc_y = (1.0 - uv.y) * 2.0 - 1.0;
    let clip_space = vec4<f32>(ndc_x, ndc_y, 1.0, 1.0);
    let world_pos_h = camera.inv_view_proj * clip_space;
    let world_pos = world_pos_h.xyz / world_pos_h.w;
    let view_dir = world_pos - camera.eye_pos.xyz;
    
    let env_color = sample_equirectangular(view_dir);
    return vec4<f32>(env_color, 1.0);
}
