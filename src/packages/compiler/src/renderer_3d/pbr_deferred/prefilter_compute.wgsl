const PI: f32 = 3.14159265359;

@group(0) @binding(0) var t_environment: texture_2d<f32>;
@group(0) @binding(1) var s_environment: sampler;

struct PrefilterParams {
    roughness: f32,
};
@group(0) @binding(2) var<uniform> params: PrefilterParams;

@group(1) @binding(0) var output_prefiltered: texture_storage_2d<rgba16float, write>;

fn radical_inverse_vdc(bits_in: u32) -> f32 {
    var bits = bits_in;
    bits = (bits << 16u) | (bits >> 16u);
    bits = ((bits & 0x55555555u) << 1u) | ((bits & 0xAAAAAAAAu) >> 1u);
    bits = ((bits & 0x33333333u) << 2u) | ((bits & 0xCCCCCCCCu) >> 2u);
    bits = ((bits & 0x0F0F0F0Fu) << 4u) | ((bits & 0xF0F0F0F0u) >> 4u);
    bits = ((bits & 0x00FF00FFu) << 8u) | ((bits & 0xFF00FF00u) >> 8u);
    return f32(bits) * 2.3283064365386963e-10;
}

fn hammersley(i: u32, n: u32) -> vec2<f32> {
    return vec2<f32>(f32(i) / f32(n), radical_inverse_vdc(i));
}

fn sample_equirectangular_lod(v: vec3<f32>, lod: f32) -> vec3<f32> {
    let normalized_v = normalize(v);
    var uv = vec2<f32>(
        atan2(normalized_v.z, normalized_v.x) / (2.0 * PI) + 0.5,
        asin(normalized_v.y) / PI + 0.5
    );
    uv.y = 1.0 - uv.y;
    return textureSampleLevel(t_environment, s_environment, uv, lod).rgb;
}

fn dir_from_uv(uv: vec2<f32>) -> vec3<f32> {
    let phi = (uv.x - 0.5) * 2.0 * PI;
    let elevation = (0.5 - uv.y) * PI;
    return vec3<f32>(
        cos(elevation) * cos(phi),
        sin(elevation),
        cos(elevation) * sin(phi)
    );
}

fn distributionGGX(NdotH: f32, roughness: f32) -> f32 {
    let a = roughness * roughness;
    let a2 = a * a;
    let NdotH2 = NdotH * NdotH;

    let nom = a2;
    var denom = (NdotH2 * (a2 - 1.0) + 1.0);
    denom = PI * denom * denom;

    return nom / max(denom, 0.0000001);
}

fn importance_sample_ggx(xi: vec2<f32>, n: vec3<f32>, roughness: f32) -> vec3<f32> {
    let a = roughness * roughness;
    let phi = 2.0 * PI * xi.x;
    let cos_theta = clamp(sqrt((1.0 - xi.y) / (1.0 + (a * a - 1.0) * xi.y)), 0.0, 1.0);
    let sin_theta = sqrt(max(1.0 - cos_theta * cos_theta, 0.0));

    let h = vec3<f32>(cos(phi) * sin_theta, sin(phi) * sin_theta, cos_theta);

    let up = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), abs(n.y) > 0.999);
    let tangent = normalize(cross(up, n));
    let bitangent = cross(n, tangent);

    return normalize(tangent * h.x + bitangent * h.y + n * h.z);
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let dims = textureDimensions(output_prefiltered);
    if (id.x >= dims.x || id.y >= dims.y) {
        return;
    }

    let uv = vec2<f32>(
        (f32(id.x) + 0.5) / f32(dims.x),
        (f32(id.y) + 0.5) / f32(dims.y)
    );

    let N = normalize(dir_from_uv(uv));
    let R = N;
    let V = R;

    if (params.roughness < 0.01) {
        let mirror = sample_equirectangular_lod(R, 0.0);
        textureStore(output_prefiltered, vec2<i32>(id.xy), vec4<f32>(mirror, 1.0));
        return;
    }

    let env_dims = vec2<f32>(textureDimensions(t_environment));
    let sa_texel = 4.0 * PI / max(env_dims.x * env_dims.y, 1.0);

    var prefiltered_color = vec3<f32>(0.0);
    var total_weight: f32 = 0.0;
    const SAMPLE_COUNT: u32 = 1024u;

    for (var i: u32 = 0u; i < SAMPLE_COUNT; i = i + 1u) {
        let xi = hammersley(i, SAMPLE_COUNT);
        let H = importance_sample_ggx(xi, N, params.roughness);
        let L = normalize(2.0 * dot(V, H) * H - V);

        let NdotL = max(dot(N, L), 0.0);
        let NdotH = max(dot(N, H), 0.0);
        let VdotH = max(dot(V, H), 0.0);

        if (NdotL > 0.0) {
            let D = distributionGGX(NdotH, params.roughness);
            let pdf = max((D * NdotH / (4.0 * VdotH)) + 0.0001, 0.0001);
            let sa_sample = 1.0 / (f32(SAMPLE_COUNT) * pdf + 0.0001);
            let mip_level = clamp(0.5 * log2(sa_sample / sa_texel), 0.0, 7.0);

            prefiltered_color += sample_equirectangular_lod(L, mip_level) * NdotL;
            total_weight += NdotL;
        }
    }

    prefiltered_color = prefiltered_color / max(total_weight, 0.0001);

    textureStore(output_prefiltered, vec2<i32>(id.xy), vec4<f32>(prefiltered_color, 1.0));
}
