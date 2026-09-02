struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) tangent: vec3<f32>,
    @location(4) bitangent: vec3<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) tangent: vec3<f32>,
    @location(3) bitangent: vec3<f32>,
    @location(4) world_position: vec4<f32>,
};

struct Camera {
    view_proj: mat4x4<f32>,
    eye_pos: vec3<f32>,
};
@group(1) @binding(0) var<uniform> camera: Camera;

@vertex
fn main(model: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    out.world_position = vec4<f32>(model.position, 1.0);
    out.clip_position = camera.view_proj * out.world_position;
    out.uv = model.uv;
    out.normal = model.normal;
    out.tangent = model.tangent;
    out.bitangent = model.bitangent;
    
    // Fix zero tangents which cause NaNs in fragment shader normal mapping
    if length(out.tangent) < 0.001 {
        let up = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), abs(out.normal.z) < 0.999);
        out.tangent = normalize(cross(up, out.normal));
        out.bitangent = cross(out.normal, out.tangent);
    }
    
    return out;
}
