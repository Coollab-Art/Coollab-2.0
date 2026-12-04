//! Where an image sits in the 2D HirNodes' space: its height spanning y from -1 at its bottom to
//! 1 at its top, centred, its width as its aspect ratio takes it - where `HirImagePixels` places
//! its pixels, and where a function reading an image reads it (`FunctionShader`). Written once,
//! as WGSL expressions each shader composes, so the two cannot drift
//! (`284-Image Inputs and Image Pixels.md`).

/// The WGSL expression of the position of `point` - in pixels of an image `size` pixels large,
/// from its top left corner, y counting down, a texel's centre at half-integers - in the 2D
/// space. `point` and `size` name `vec2<f32>` values.
pub fn position_of_texel_wgsl(point: &str, size: &str) -> String {
    format!("vec2<f32>(2.0 * {point}.x - {size}.x, {size}.y - 2.0 * {point}.y) / {size}.y")
}

/// The WGSL expression of the uv of `position`, a point of the 2D space, over an image `size`
/// pixels large: from (0, 0) at its bottom left corner to (1, 1) at its top right.
/// `position` and `size` name `vec2<f32>` values.
pub fn uv_of_position_wgsl(position: &str, size: &str) -> String {
    format!("0.5 * vec2<f32>({position}.x * {size}.y / {size}.x, {position}.y) + 0.5")
}
