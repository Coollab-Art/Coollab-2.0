use num_traits::Num;

#[derive(Debug, Clone)]
pub struct Rect<T: Num> {
    pub x: T, // TODO specify which corner this is
    pub y: T, // TODO specify which corner this is
    pub w: T,
    pub h: T,
}
