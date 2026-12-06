// The units and axes, defined once: the twin of `slots`'s `frame.rs`, which a unit test holds it
// to. A pixel is addressed from the image's top-left corner, `y` down,
// its centre at half-integers, as `@builtin(position)` is; `size` is the image's, in pixels.

// The point of the scene frame at `pixel`: the image's centre at the origin, `y` up, 1 half the
// image's height.
fn scene_from_pixel(pixel: vec2f, size: vec2f) -> vec2f {
    return vec2f(2.0 * pixel.x - size.x, size.y - 2.0 * pixel.y) / size.y;
}

// The pixel at `position`, a point of the scene frame.
fn pixel_from_scene(position: vec2f, size: vec2f) -> vec2f {
    return vec2f(position.x * size.y + size.x, size.y - position.y * size.y) / 2.0;
}

// How many pixels a length of 1 in the scene frame spans.
fn pixels_per_scene_unit(size: vec2f) -> f32 {
    return 0.5 * size.y;
}

// The texture uv, `(0, 0)` at the image's top-left corner, of `position`.
fn uv_from_scene(position: vec2f, size: vec2f) -> vec2f {
    return pixel_from_scene(position, size) / size;
}

// The point of the scene frame at the texture uv `uv`.
fn scene_from_uv(uv: vec2f, size: vec2f) -> vec2f {
    return scene_from_pixel(uv * size, size);
}

// The GL normalized coordinate, `(0, 0)` at the image's bottom-left corner, `y` up, of `position`.
fn gl_uv_from_scene(position: vec2f, size: vec2f) -> vec2f {
    let uv = uv_from_scene(position, size);
    return vec2f(uv.x, 1.0 - uv.y);
}

// The point of the scene frame at the GL normalized coordinate `gl_uv`.
fn scene_from_gl_uv(gl_uv: vec2f, size: vec2f) -> vec2f {
    return scene_from_uv(vec2f(gl_uv.x, 1.0 - gl_uv.y), size);
}

// The texture uv of `position`, a point of the scene frame, over an image spanning the region
// from `min` to `max` of it.
fn uv_from_scene_in_region(position: vec2f, min: vec2f, max: vec2f) -> vec2f {
    return vec2f((position.x - min.x) / (max.x - min.x), (max.y - position.y) / (max.y - min.y));
}

// The point of the scene frame at the texture uv `uv` of an image spanning the region from `min`
// to `max`.
fn scene_from_uv_in_region(uv: vec2f, min: vec2f, max: vec2f) -> vec2f {
    return vec2f(min.x + uv.x * (max.x - min.x), max.y - uv.y * (max.y - min.y));
}

// The clip-space `xy` of `position`, what a vertex stage outputs: `y` up, `-1` and `1` at the
// edges.
fn clip_from_scene(position: vec2f, size: vec2f) -> vec2f {
    return vec2f(position.x * size.y / size.x, position.y);
}

// The clip-space `xy` at the texture uv `uv`.
fn clip_from_uv(uv: vec2f) -> vec2f {
    return vec2f(2.0 * uv.x - 1.0, 1.0 - 2.0 * uv.y);
}

// The texture uv at the clip-space `xy` `clip`.
fn uv_from_clip(clip: vec2f) -> vec2f {
    return vec2f(0.5 * clip.x + 0.5, 0.5 - 0.5 * clip.y);
}

// The texture uv of an equirectangular image `direction` looks at, around `Z` (up the top row).
fn equirectangular_uv_from_direction(direction: vec3f) -> vec2f {
    let unit = normalize(direction);
    return vec2f(
        atan2(-unit.y, unit.x) / 6.283185307179586 + 0.5,
        0.5 - asin(clamp(unit.z, -1.0, 1.0)) / 3.141592653589793,
    );
}

// The unit direction an equirectangular image shows at the texture uv `uv`.
fn direction_from_equirectangular_uv(uv: vec2f) -> vec3f {
    let longitude = (uv.x - 0.5) * 6.283185307179586;
    let latitude = (0.5 - uv.y) * 3.141592653589793;
    return vec3f(
        cos(latitude) * cos(longitude),
        -cos(latitude) * sin(longitude),
        sin(latitude),
    );
}
