struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) normal: vec3f,
};

@vertex
fn main(
    @location(0) position: vec3f,
    @location(1) normal: vec3f
) -> VertexOutput {
    var out: VertexOutput;
    // Cheap isometric-ish projection - just enough to see three faces of the cube,
    // and to keep z inside [0, 1]. No matrices: this test is about the vertex
    // buffer and the index buffer, not about transforms.
    out.clip_position = vec4f(
        (position.x - position.z) * 0.6,
        position.y * 0.7 + (position.x + position.z) * 0.3,
        position.z * 0.3 + 0.5,
        1.0,
    );
    out.normal = normal;
    return out;
}
