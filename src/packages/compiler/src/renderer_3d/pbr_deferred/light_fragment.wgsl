@group(0) @binding(0) var t_albedo: texture_2d<f32>;
@group(0) @binding(1) var t_normal: texture_2d<f32>;
@group(0) @binding(2) var t_world_position: texture_2d<f32>;

struct Camera {
    eye_pos: vec3<f32>,
};
@group(0) @binding(3) var<uniform> camera: Camera;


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
    
    return vec4<f32>(diffuse + ambient, 1.0);
}
