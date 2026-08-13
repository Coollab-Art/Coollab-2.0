@group(0) @binding(0) var t_albedo: texture_2d<f32>;
@group(0) @binding(1) var t_normal: texture_2d<f32>;
@group(0) @binding(2) var t_world_position: texture_2d<f32>;

struct Camera {
    eye_pos: vec3<f32>,
};
@group(0) @binding(3) var<uniform> camera: Camera;

// {LIGHT_BINDINGS}

const PI: f32 = 3.14159265359;

// ACES filmic tone mapping curve
fn aces_film(x: vec3<f32>) -> vec3<f32> {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn distributionGGX(N: vec3<f32>, H: vec3<f32>, roughness: f32) -> f32 {
    let a = roughness * roughness;
    let a2 = a * a;
    let NdotH = max(dot(N, H), 0.0);
    let NdotH2 = NdotH * NdotH;

    let nom = a2;
    var denom = (NdotH2 * (a2 - 1.0) + 1.0);
    denom = PI * denom * denom;

    return nom / max(denom, 0.0000001);
}

fn geometrySchlickGGX(NdotV: f32, roughness: f32) -> f32 {
    let r = (roughness + 1.0);
    let k = (r * r) / 8.0;

    let nom = NdotV;
    let denom = NdotV * (1.0 - k) + k;

    return nom / denom;
}

fn geometrySmith(N: vec3<f32>, V: vec3<f32>, L: vec3<f32>, roughness: f32) -> f32 {
    let NdotV = max(dot(N, V), 0.0);
    let NdotL = max(dot(N, L), 0.0);
    let ggx2 = geometrySchlickGGX(NdotV, roughness);
    let ggx1 = geometrySchlickGGX(NdotL, roughness);

    return ggx1 * ggx2;
}

fn fresnelSchlick(cosTheta: f32, F0: vec3<f32>) -> vec3<f32> {
    return F0 + (1.0 - F0) * pow(clamp(1.0 - cosTheta, 0.0, 1.0), 5.0);
}

fn get_light_radiance(
    light_type: u32,
    light_pos: vec3<f32>,
    light_dir: vec3<f32>,
    light_color: vec3<f32>,
    light_range: f32,
    light_angles: vec2<f32>,
    world_pos: vec3<f32>,
    out_L: ptr<function, vec3<f32>>
) -> vec3<f32> {
    var radiance = vec3<f32>(0.0);
    
    if (light_type == 1u) { // Directional
        *out_L = normalize(-light_dir);
        radiance = light_color;
    } else if (light_type == 2u || light_type == 3u) { // Point or Spot
        let light_vec = light_pos - world_pos;
        let distance_sq = dot(light_vec, light_vec);
        let distance = sqrt(distance_sq);
        *out_L = light_vec / max(distance, 0.00001);
        
        var distance_attenuation = 1.0 / max(distance_sq, 0.00001);
        if (light_range > 0.0) {
            let factor = distance_sq / (light_range * light_range);
            let smooth_factor = clamp(1.0 - (factor * factor), 0.0, 1.0);
            distance_attenuation = (smooth_factor * smooth_factor) / max(distance_sq, 0.00001);
        }
        
        if (light_type == 3u) { // Spot
            let cd = dot(normalize(light_dir), -(*out_L));
            let inner = light_angles.x;
            let outer = light_angles.y;
            let light_angle_scale = 1.0 / max(0.001, cos(inner) - cos(outer));
            let light_angle_offset = -cos(outer) * light_angle_scale;
            var angular_attenuation = clamp(cd * light_angle_scale + light_angle_offset, 0.0, 1.0);
            angular_attenuation = angular_attenuation * angular_attenuation;
            
            distance_attenuation *= angular_attenuation;
        }
        radiance = light_color * distance_attenuation;
    }
    
    return radiance;
}

fn evaluate_punctual_light(
    l_type: u32,
    l_pos: vec3<f32>,
    l_dir: vec3<f32>,
    l_color: vec3<f32>,
    l_range: f32,
    l_angles: vec2<f32>,
    world_pos: vec3<f32>,
    n: vec3<f32>,
    V: vec3<f32>,
    albedo: vec3<f32>,
    metallic: f32,
    roughness: f32,
    F0: vec3<f32>,
) -> vec3<f32> {
    var L = vec3<f32>(0.0);
    let radiance = get_light_radiance(l_type, l_pos, l_dir, l_color, l_range, l_angles, world_pos, &L);
    
    let H = normalize(V + L);
    
    // Cook-Torrance BRDF
    let NDF = distributionGGX(n, H, roughness);
    let G = geometrySmith(n, V, L, roughness);
    let F = fresnelSchlick(max(dot(H, V), 0.0), F0);
    
    let numerator = NDF * G * F;
    let denominator = 4.0 * max(dot(n, V), 0.0) * max(dot(n, L), 0.0) + 0.0001;
    let specular = numerator / denominator;
    
    let kS = F;
    var kD = vec3<f32>(1.0) - kS;
    kD *= 1.0 - metallic;
    
    let NdotL = max(dot(n, L), 0.0);
    return (kD * albedo / PI + specular) * radiance * NdotL;
}

@fragment
fn main(@builtin(position) coord: vec4<f32>) -> @location(0) vec4<f32> {
    let tc = vec2<i32>(coord.xy);
    let albedo_met = textureLoad(t_albedo, tc, 0);
    let normal_rough = textureLoad(t_normal, tc, 0);
    let world_pos_tex = textureLoad(t_world_position, tc, 0);

    let albedo = albedo_met.rgb;
    let metallic = albedo_met.a;
    let n = normalize(normal_rough.rgb);
    let roughness = max(normal_rough.a, 0.04);
    let world_pos = world_pos_tex.xyz;
    
    // Background / empty space
    if (length(normal_rough.rgb) < 0.1) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }

    let V = normalize(camera.eye_pos - world_pos);
    let NdotV = max(dot(n, V), 0.0);

    var F0 = vec3<f32>(0.04);
    F0 = mix(F0, albedo, metallic);

    // Lighting Evaluation
    var Lo = vec3<f32>(0.0);
    
    // {LIGHT_EVALUATION}
    
    // Basic ambient for now
    let ambient = vec3<f32>(0.03) * albedo;
    
    let linear_color = Lo + ambient;
    
    // Tone mapping (ACES)
    let mapped_color = aces_film(linear_color);
    
    // Gamma correction
    let final_color = pow(mapped_color, vec3<f32>(1.0 / 2.2));
    
    return vec4<f32>(final_color, 1.0);
}
