@group(0) @binding(0) var t_linear: texture_2d<f32>;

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
    let sample = textureLoad(t_linear, tc, 0);
    if (sample.a <= 0.0) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    
    // Tone mapping (ACES)
    let mapped_color = aces_film(sample.rgb);
    
    // It stays linear: the root converts it to the encoding its caller asks.
    let final_color = mapped_color;
    
    return vec4<f32>(final_color, sample.a);
}
