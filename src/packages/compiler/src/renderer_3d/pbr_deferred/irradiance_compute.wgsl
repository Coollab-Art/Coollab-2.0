const PI: f32 = 3.14159265359;

@group(0) @binding(0) var t_environment: texture_2d<f32>;
@group(0) @binding(1) var s_environment: sampler;

@group(1) @binding(0) var output_irradiance: texture_storage_2d<rgba16float, write>;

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

fn sample_equirectangular(v: vec3<f32>) -> vec3<f32> {
    let normalized_v = normalize(v);
    var uv = vec2<f32>(
        atan2(normalized_v.z, normalized_v.x) / (2.0 * PI) + 0.5,
        asin(normalized_v.y) / PI + 0.5
    );
    uv.y = 1.0 - uv.y;
    return textureSampleLevel(t_environment, s_environment, uv, 0.0).rgb;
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

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let dims = textureDimensions(output_irradiance);
    if (id.x >= dims.x || id.y >= dims.y) {
        return;
    }

    let uv = vec2<f32>(
        (f32(id.x) + 0.5) / f32(dims.x),
        (f32(id.y) + 0.5) / f32(dims.y)
    );

    let N = normalize(dir_from_uv(uv));

    let up = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), abs(N.y) > 0.999);
    let right = normalize(cross(up, N));
    let forward = cross(N, right);

    var irradiance = vec3<f32>(0.0);
    const SAMPLE_COUNT: u32 = 1024u;

    for (var i: u32 = 0u; i < SAMPLE_COUNT; i = i + 1u) {
        let xi = hammersley(i, SAMPLE_COUNT);
        let phi = 2.0 * PI * xi.x;
        let cos_theta = sqrt(1.0 - xi.y);
        let sin_theta = sqrt(xi.y);

        let tangent_sample = vec3<f32>(cos(phi) * sin_theta, sin(phi) * sin_theta, cos_theta);
        let sample_vec = normalize(tangent_sample.x * right + tangent_sample.y * forward + tangent_sample.z * N);

        irradiance += sample_equirectangular(sample_vec);
    }

    irradiance = irradiance / f32(SAMPLE_COUNT);

    textureStore(output_irradiance, vec2<i32>(id.xy), vec4<f32>(irradiance, 1.0));
}
