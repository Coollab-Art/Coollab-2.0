use num_traits::Num;

#[derive(Debug, Clone)]
pub struct Rect<T: Num> {
    pub x: T, // TODO(Utils) specify which corner this is
    pub y: T, // TODO(Utils) specify which corner this is
    pub w: T,
    pub h: T,
}
