/// Map a normalized value (0.0..1.0) to a discrete integer in min..=max (both inclusive),
/// with equal-sized bins. E.g. with min=0, max=2: 0.0..0.333 -> 0, 0.333..0.666 -> 1, 0.666..1.0 -> 2.
/// Does not clamp: values outside 0.0..1.0 will produce results outside min..=max.
pub fn lerp_int(normalized_value: f64, min: i64, max: i64) -> i64 {
    let count = (max - min + 1) as f64;
    min + (normalized_value * count) as i64
}

pub fn number_of_digits(value: u32) -> usize {
    value.checked_ilog10().unwrap_or(0) as usize + 1
}

/// `duration` in milliseconds, how every timing of ours is shown.
pub fn in_milliseconds(duration: std::time::Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

/// `bytes` in mebibytes (2^20 bytes), for a memory readout labelled MiB. A
/// file's size shown to the user is [`crate::format_file_size`]'s, in MB.
pub fn in_mebibytes(bytes: u64) -> f64 {
    bytes as f64 / f64::from(1 << 20)
}

/// `bytes` in gibibytes (2^30 bytes), for showing a size.
pub fn in_gibibytes(bytes: u64) -> f64 {
    bytes as f64 / f64::from(1 << 30)
}

/// The greatest number dividing both `a` and `b`: the other when one is 0.
pub fn greatest_common_divisor(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_number_of_digits() {
        assert_eq!(number_of_digits(0), 1);
        assert_eq!(number_of_digits(9), 1);
        assert_eq!(number_of_digits(10), 2);
        assert_eq!(number_of_digits(99), 2);
        assert_eq!(number_of_digits(100), 3);
    }

    #[test]
    fn greatest_common_divisor_of_two_sample_rates() {
        assert_eq!(greatest_common_divisor(44_100, 48_000), 300);
        assert_eq!(greatest_common_divisor(48_000, 44_100), 300);
        assert_eq!(greatest_common_divisor(0, 7), 7);
    }

    #[test]
    fn lerp_int_zero_maps_to_min() {
        assert_eq!(lerp_int(0.0, 0, 10), 0);
        assert_eq!(lerp_int(0.0, -5, 5), -5);
    }

    #[test]
    fn lerp_int_three_bins() {
        // min=0, max=2: 0.0..0.333 -> 0, 0.333..0.666 -> 1, 0.666..1.0 -> 2
        assert_eq!(lerp_int(0.0, 0, 2), 0);
        assert_eq!(lerp_int(0.2, 0, 2), 0);
        assert_eq!(lerp_int(0.4, 0, 2), 1);
        assert_eq!(lerp_int(0.6, 0, 2), 1);
        assert_eq!(lerp_int(0.7, 0, 2), 2);
    }

    #[test]
    fn lerp_int_just_below_one_stays_in_range() {
        // The "0.666..1.0 -> 2" bin: anything < 1.0 should land at max.
        assert_eq!(lerp_int(0.999, 0, 2), 2);
    }

    #[test]
    fn lerp_int_negative_range() {
        assert_eq!(lerp_int(0.0, -3, 3), -3);
        assert_eq!(lerp_int(0.5, -3, 3), 0);
    }

    #[test]
    fn lerp_int_min_equals_max_returns_that_value() {
        assert_eq!(lerp_int(0.0, 7, 7), 7);
        assert_eq!(lerp_int(0.5, 7, 7), 7);
    }
}
