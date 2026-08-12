@group(0) @binding(0) var t_albedo: texture_2d<f32>;
@group(0) @binding(1) var t_normal: texture_2d<f32>;
@group(0) @binding(2) var t_world_position: texture_2d<f32>;

struct Camera {
    eye_pos: vec3<f32>,
};
@group(0) @binding(3) var<uniform> camera: Camera;

// ACES filmic tone mapping curve
fn aces_film(x: vec3<f32>) -> vec3<f32> {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment
fn main(@builtin(position) coord: vec4<f32>) -> @location(0) vec4<f32> {
    let tc = vec2<i32>(coord.xy);
    let albedo_met = textureLoad(t_albedo, tc, 0);
    let normal_rough = textureLoad(t_normal, tc, 0);
    let world_pos_tex = textureLoad(t_world_position, tc, 0);

    let albedo = albedo_met.rgb;
    let n = normalize(normal_rough.rgb);
    let world_pos = world_pos_tex.xyz;
    
    // Background / empty space
    if (length(normal_rough.rgb) < 0.1) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }

    let V = normalize(camera.eye_pos - world_pos);
    let NdotV = max(dot(n, V), 0.0);

    let light_dir = normalize(vec3<f32>(1.0, 1.0, 1.0));
    let ndotl = max(dot(n, light_dir), 0.0);
    
    // Extremely simplified lambert diffuse for now
    let diffuse = albedo * ndotl;
    let ambient = albedo * 0.1;
    
    let linear_color = diffuse + ambient;
    
    // Tone mapping (ACES)
    let mapped_color = aces_film(linear_color);
    
    // Gamma correction
    let final_color = pow(mapped_color, vec3<f32>(1.0 / 2.2));
    
    return vec4<f32>(final_color, 1.0);
}
