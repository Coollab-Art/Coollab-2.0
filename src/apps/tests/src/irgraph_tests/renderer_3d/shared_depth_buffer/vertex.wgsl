// Positions are already in clip space (x, y, z); z sets the depth directly.
@vertex
fn main(@location(0) position: vec3f) -> @builtin(position) vec4f {
    return vec4f(position, 1.0);
}
