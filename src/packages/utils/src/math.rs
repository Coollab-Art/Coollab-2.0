/// Map a normalized value (0.0..1.0) to a discrete integer in min..=max (both inclusive),
/// with equal-sized bins. E.g. with min=0, max=2: 0.0..0.333 -> 0, 0.333..0.666 -> 1, 0.666..1.0 -> 2.
/// Does not clamp: values outside 0.0..1.0 will produce results outside min..=max.
pub fn lerp_int(normalized_value: f64, min: i64, max: i64) -> i64 {
    let count = (max - min + 1) as f64;
    min + (normalized_value * count) as i64
}
