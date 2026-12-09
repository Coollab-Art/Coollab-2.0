// Reads the depth with `textureLoad` at the pixel's own position - no sampler (a depth texture
// is not filterable), and the fullscreen `uv` goes unused.

@group(0) @binding(0) var depth_texture: texture_depth_2d;

@fragment
fn main(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let depth = textureLoad(depth_texture, vec2<i32>(position.xy), 0);
    return vec4f(vec3f(depth), 1.0);
}
