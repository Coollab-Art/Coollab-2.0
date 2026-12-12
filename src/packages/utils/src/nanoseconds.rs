//! Seconds and the nanoseconds a time is held in.

pub const NANOSECONDS_PER_SECOND: i64 = 1_000_000_000;

/// Rounded, so decimal seconds stay exact (0.1 s is 100_000_000 ns), and saturating past the
/// range an `i64` holds, about 292 years.
pub fn nanoseconds_of_seconds(seconds: f64) -> i64 {
    (seconds * NANOSECONDS_PER_SECOND as f64).round() as i64
}

pub fn seconds_of_nanoseconds(nanoseconds: i64) -> f64 {
    nanoseconds as f64 / NANOSECONDS_PER_SECOND as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimal_seconds_stay_exact() {
        assert_eq!(nanoseconds_of_seconds(0.1), 100_000_000);
    }
}
