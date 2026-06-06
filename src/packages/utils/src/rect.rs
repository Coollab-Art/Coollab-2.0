use crate::ImageSize;
use num_traits::Num;

/// Axis-aligned rectangle. `(x, y)` is the top-left corner, in the same
/// coordinate space as whoever produced the rect (screen / texture pixels,
/// y-down). `w`/`h` are the width and height.
#[derive(Debug, Clone, Copy)]
pub struct Rect<T: Num> {
    pub x: T,
    pub y: T,
    pub w: T,
    pub h: T,
}

impl Rect<f32> {
    /// A rect of the given size with its top-left corner at the origin.
    pub fn from_size(size: ImageSize) -> Self {
        Self {
            x: 0.,
            y: 0.,
            w: size.width as f32,
            h: size.height as f32,
        }
    }
}
