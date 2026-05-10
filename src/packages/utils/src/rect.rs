use num_traits::Num;

/// Axis-aligned rectangle. The corner that `(x, y)` refers to is currently
/// unspecified — see the TODOs.
#[derive(Debug, Clone)]
pub struct Rect<T: Num> {
    pub x: T, // TODO(Utils) specify which corner this is
    pub y: T, // TODO(Utils) specify which corner this is
    pub w: T,
    pub h: T,
}
