/// `clamp` that never panics, for a number or anything ordered: the standard
/// `clamp` panics when `min` is above `max`, or when a float bound is `NaN`.
/// Below `min` gives `min`, else above `max` gives `max` - so inverted bounds
/// give `min` below it and `max` otherwise; a bound that compares with
/// nothing (`NaN`) bounds nothing, and a `NaN` value stays `NaN`.
pub trait Clamped: PartialOrd + Sized {
    fn clamped(self, min: Self, max: Self) -> Self {
        if self < min {
            min
        } else if self > max {
            max
        } else {
            self
        }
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
    fn inverted_or_nan_bounds_do_not_panic() {
        assert_eq!(0.0.clamped(10.0, 5.0), 10.0);
        assert_eq!(20.0.clamped(10.0, 5.0), 5.0);
        assert_eq!(3.0.clamped(f64::NAN, 1.0), 1.0);
        assert_eq!(3.0.clamped(f64::NAN, f64::NAN), 3.0);
        assert!(f64::NAN.clamped(0.0, 1.0).is_nan());
    }
}
