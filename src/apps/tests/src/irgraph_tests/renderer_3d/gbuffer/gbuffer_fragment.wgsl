struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) world_position: vec3f,
    @location(1) normal: vec3f,
};

struct FragmentOutput {
    @location(0) albedo: vec4f,
    @location(1) normal: vec4f,
};

@fragment
fn main(in: VertexOutput) -> FragmentOutput {
    var out: FragmentOutput;
    
    // Hardcoded Material Properties
    let object_color = vec3f(0.0, 1.0, 1.0); // Cyan
    
    out.albedo = vec4f(object_color, 1.0);
    // Remap normal from [-1, 1] to [0, 1] so it can be stored in Rgba8Unorm
    out.normal = vec4f(normalize(in.normal) * 0.5 + 0.5, 1.0);
    
    return out;
}