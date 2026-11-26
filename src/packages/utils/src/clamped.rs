/// `clamp` that never panics, for a number or anything ordered: the standard
/// `clamp` panics when `min` is above `max`, or when a float bound is `NaN`.
/// When the bounds cross, `min` wins, as CSS's `min-width` wins over its
/// `max-width`: a minimum is what the caller needs, a maximum what it can
/// spare. A bound that compares with nothing (`NaN`) bounds nothing, and a
/// `NaN` value stays `NaN`.
pub trait Clamped: PartialOrd + Sized {
    fn clamped(self, min: Self, max: Self) -> Self {
        let at_most_max = if self > max { max } else { self };
        if at_most_max < min { min } else { at_most_max }
    }
}

impl<T: PartialOrd> Clamped for T {}

#[cfg(test)]
mod tests {
    use super::Clamped;

    #[test]
    fn bounds_in_order_clamp_as_the_standard_clamp_does() {
        assert_eq!(5.0.clamped(0.0, 1.0), 1.0);
        assert_eq!((-5).clamped(0, 10), 0);
        assert_eq!(0.5.clamped(0.0, 1.0), 0.5);
    }

    #[test]
    fn crossed_bounds_give_the_min_whatever_the_value() {
        for value in [0.0, 7.0, 20.0] {
            assert_eq!(value.clamped(10.0, 5.0), 10.0);
        }
    }

    #[test]
    fn a_nan_bound_bounds_nothing_and_a_nan_value_stays_nan() {
        assert_eq!(3.0.clamped(f64::NAN, 1.0), 1.0);
        assert_eq!((-3.0).clamped(0.0, f64::NAN), 0.0);
        assert_eq!(3.0.clamped(f64::NAN, f64::NAN), 3.0);
        assert!(f64::NAN.clamped(0.0, 1.0).is_nan());
    }
}
