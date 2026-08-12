@group(0) @binding(0) var t_albedo: texture_2d<f32>;
@group(0) @binding(1) var t_normal: texture_2d<f32>;
@group(0) @binding(2) var t_world_position: texture_2d<f32>;

struct Camera {
    eye_pos: vec3<f32>,
};
@group(0) @binding(3) var<uniform> camera: Camera;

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

    // Hardcoded directional light for now
    let L = normalize(vec3<f32>(1.0, 1.0, 1.0));
    let H = normalize(V + L);
    let radiance = vec3<f32>(3.0); // Intensity of the light
    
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
    let Lo = (kD * albedo / PI + specular) * radiance * NdotL;
    
    // Basic ambient for now
    let ambient = vec3<f32>(0.03) * albedo;
    
    let linear_color = Lo + ambient;
    
    // Tone mapping (ACES)
    let mapped_color = aces_film(linear_color);
    
    // Gamma correction
    let final_color = pow(mapped_color, vec3<f32>(1.0 / 2.2));
    
    return vec4<f32>(final_color, 1.0);
}
