//! The number widget's arithmetic, apart from egui: what a drag does to the
//! value, where the fill runs, where the ruler's ticks fall.

use slots::{DragSpeed, EditingSpec, SoftRange, ValueRange};

/// A CSS cm, in points: what a drag speed per cm is measured against.
pub const POINTS_PER_CM: f64 = 96.0 / 2.54;

/// Vertical travel, in points, around the press height that leaves the
/// speed at x1, so a slightly diagonal drag does not change it.
const SPEED_DEAD_ZONE_IN_POINTS: f64 = 15.0;

/// Vertical travel, in points past the dead zone, that doubles the speed
/// (up) or halves it (down).
const POINTS_PER_SPEED_DOUBLING: f64 = 40.0;

/// Horizontal travel, in points, a logarithmic drag rests on 0 before it
/// crosses to the other sign.
const ZERO_REST_IN_POINTS: f64 = 10.0;

/// What multiplies the drag speed, `up_in_points` above the press height
/// (negative below): continuous, x1 within the dead zone.
pub fn speed_multiplier(up_in_points: f64) -> f64 {
    let beyond = up_in_points.signum() * (up_in_points.abs() - SPEED_DEAD_ZONE_IN_POINTS).max(0.0);
    (beyond / POINTS_PER_SPEED_DOUBLING).exp2().clamp(1e-4, 1e4)
}

/// How a logarithmic drag maps its position, moving by decades, onto values:
/// `near_zero` is the smallest magnitude it shows before 0, and the drag
/// rests on 0 over `zero_rest_in_decades` before crossing to the other sign.
/// Dragging right always increases the value, whatever its sign.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LogMapping {
    pub near_zero: f64,
    pub zero_rest_in_decades: f64,
}

impl LogMapping {
    /// For a drag going `decades_per_cm`, near zero at `near_zero`.
    pub fn new(near_zero: f64, decades_per_cm: f64) -> Self {
        Self {
            near_zero,
            zero_rest_in_decades: decades_per_cm * ZERO_REST_IN_POINTS / POINTS_PER_CM,
        }
    }

    pub fn position_of(&self, value: f64) -> f64 {
        let half = self.zero_rest_in_decades / 2.0;
        if value.abs() < self.near_zero {
            return 0.0;
        }
        value.signum() * (half + (value.abs() / self.near_zero).log10())
    }

    pub fn value_at(&self, position: f64) -> f64 {
        let half = self.zero_rest_in_decades / 2.0;
        if position.abs() <= half {
            return 0.0;
        }
        position.signum() * self.near_zero * 10f64.powf(position.abs() - half)
    }
}

/// The smallest magnitude a logarithmic drag shows before 0: the step when
/// there is one, else a ten-thousandth of the display range, else `1e-4`.
pub fn near_zero(step: Option<f64>, range: &SoftRange) -> f64 {
    step.or_else(|| {
        range
            .both_ends()
            .map(|range| (range.max.0 - range.min.0).abs() * 1e-4)
            .filter(|span| *span > 0.0)
    })
    .unwrap_or(1e-4)
}

/// How far the drag position moves for `points` of horizontal travel, in
/// the position's unit: the value's on a linear scale, decades on a
/// logarithmic one.
pub fn travel_in_position(points: f64, speed: DragSpeed, multiplier: f64) -> f64 {
    points / POINTS_PER_CM * speed.per_cm() * multiplier
}

/// Where in a field the fill runs, as fractions of its width, and whether
/// the value is past the range it shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fill {
    pub from: f64,
    pub to: f64,
    pub past_the_range: bool,
}

/// The fill of `value` across `range`, from `anchor` (both values); `None`
/// when the range cannot be shown (empty, or on a logarithmic scale spanning
/// 0).
pub fn fill(value: f64, anchor: f64, range: ValueRange, logarithmic: bool) -> Option<Fill> {
    let (min, max) = (range.min.0, range.max.0);
    if max <= min || (logarithmic && min * max <= 0.0) {
        return None;
    }
    let (low, high) = (min.abs().log10(), max.abs().log10());
    let fraction = |value: f64| {
        if !logarithmic {
            (value - min) / (max - min)
        } else if value * min <= 0.0 {
            // Of the other sign, or 0: past the end nearer 0.
            if min > 0.0 { 0.0 } else { 1.0 }
        } else {
            (value.abs().log10() - low) / (high - low)
        }
    };
    Some(Fill {
        from: fraction(anchor).clamp(0.0, 1.0),
        to: fraction(value).clamp(0.0, 1.0),
        past_the_range: value < min || value > max,
    })
}

/// Where the fill starts: the input's identity when the range holds it, else
/// the scale's origin (0, or 1 on a logarithmic scale) when the range holds it
/// strictly inside, else the range's low end. A cycle starts at its start.
pub fn fill_anchor(
    identity: Option<f64>,
    range: ValueRange,
    logarithmic: bool,
    periodic: bool,
) -> f64 {
    let (min, max) = (range.min.0, range.max.0);
    if periodic {
        return min;
    }
    if let Some(identity) = identity.filter(|identity| (min..=max).contains(identity)) {
        return identity;
    }
    let origin = if logarithmic { 1.0 } else { 0.0 };
    if min < origin && origin < max {
        origin
    } else {
        min
    }
}

/// The spacing of a ruler's ticks: the round value (1, 2 or 5 times a power
/// of ten) at least `min_points` apart when a point is `value_per_point`.
pub fn tick_spacing(value_per_point: f64, min_points: f64) -> f64 {
    let at_least = (value_per_point * min_points).abs().max(f64::MIN_POSITIVE);
    let decade = 10f64.powf(at_least.log10().floor());
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|mantissa| mantissa * decade)
        .find(|spacing| *spacing >= at_least)
        .unwrap_or(10.0 * decade)
}

/// The decimals that show a value to `spacing`, a tick spacing or a step.
pub fn decimals_for(spacing: f64) -> usize {
    (-spacing.abs().log10())
        .ceil()
        .clamp(0.0, f64::from(EditingSpec::MAX_PRECISION)) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_speed_is_x1_within_the_dead_zone_and_doubles_per_band_beyond_it() {
        assert_eq!(speed_multiplier(0.0), 1.0);
        assert_eq!(speed_multiplier(SPEED_DEAD_ZONE_IN_POINTS), 1.0);
        assert_eq!(speed_multiplier(-SPEED_DEAD_ZONE_IN_POINTS), 1.0);
        let doubled = speed_multiplier(SPEED_DEAD_ZONE_IN_POINTS + POINTS_PER_SPEED_DOUBLING);
        assert!((doubled - 2.0).abs() < 1e-12);
        let halved = speed_multiplier(-SPEED_DEAD_ZONE_IN_POINTS - POINTS_PER_SPEED_DOUBLING);
        assert!((halved - 0.5).abs() < 1e-12);
        assert_eq!(speed_multiplier(1e6), 1e4);
    }

    #[test]
    fn a_logarithmic_drag_keeps_the_sign_and_always_increases_to_the_right() {
        let mapping = LogMapping::new(1e-3, 1.0);
        let mut previous = f64::NEG_INFINITY;
        for step in -60..=60 {
            let value = mapping.value_at(f64::from(step) * 0.1);
            assert!(value >= previous, "{previous} then {value}");
            previous = value;
        }
        for value in [0.5, 3.0, -2.0, -0.01] {
            let back = mapping.value_at(mapping.position_of(value));
            assert!(
                (back - value).abs() < 1e-9 * value.abs(),
                "{value} came back {back}"
            );
        }
    }

    #[test]
    fn a_logarithmic_drag_rests_on_zero_before_crossing() {
        let mapping = LogMapping::new(1e-3, 1.0);
        assert_eq!(mapping.value_at(0.0), 0.0);
        assert_eq!(
            mapping.value_at(mapping.zero_rest_in_decades / 2.0 * 0.99),
            0.0
        );
        assert!(mapping.value_at(mapping.zero_rest_in_decades) > 0.0);
        assert!(mapping.value_at(-mapping.zero_rest_in_decades) < 0.0);
        assert_eq!(mapping.position_of(0.0), 0.0);
    }

    #[test]
    fn near_zero_follows_the_step_else_the_range() {
        let unit = SoftRange::verified(Some(0.0), Some(10.0)).unwrap();
        assert_eq!(near_zero(Some(0.5), &unit), 0.5);
        assert!((near_zero(None, &unit) - 1e-3).abs() < 1e-15);
        assert_eq!(near_zero(None, &SoftRange::default()), 1e-4);
    }

    #[test]
    fn a_fill_anchors_at_the_identity_else_the_origin_inside_else_the_low_end() {
        let signed = ValueRange::new(-1.0, 1.0);
        assert_eq!(fill_anchor(None, signed, false, false), 0.0);
        assert_eq!(fill_anchor(Some(0.5), signed, false, false), 0.5);
        assert_eq!(
            fill_anchor(Some(4.0), signed, false, false),
            0.0,
            "outside, ignored"
        );
        let unit = ValueRange::new(0.0, 1.0);
        assert_eq!(fill_anchor(None, unit, false, false), 0.0);
        assert_eq!(
            fill_anchor(None, ValueRange::new(2.0, 10.0), false, false),
            2.0
        );
        assert_eq!(
            fill_anchor(None, ValueRange::new(0.1, 10.0), true, false),
            1.0
        );
        assert_eq!(
            fill_anchor(None, ValueRange::new(-0.5, 0.5), false, true),
            -0.5
        );
    }

    #[test]
    fn a_fill_runs_from_its_anchor_to_the_value_and_stops_at_the_edges() {
        let signed = ValueRange::new(-1.0, 1.0);
        let negative = fill(-0.5, 0.0, signed, false).unwrap();
        assert_eq!((negative.from, negative.to), (0.5, 0.25));
        let past = fill(3.0, 0.0, signed, false).unwrap();
        assert_eq!(past.to, 1.0);
        assert!(past.past_the_range);
        let zoom = fill(10.0, 1.0, ValueRange::new(0.1, 100.0), true).unwrap();
        assert!((zoom.from - 1.0 / 3.0).abs() < 1e-12);
        assert!((zoom.to - 2.0 / 3.0).abs() < 1e-12);
        assert_eq!(fill(1.0, 0.0, ValueRange::new(-1.0, 1.0), true), None);
        assert_eq!(fill(1.0, 0.0, ValueRange::new(1.0, 1.0), false), None);
    }

    #[test]
    fn ticks_fall_on_round_values_far_enough_apart() {
        assert_eq!(tick_spacing(0.01, 60.0), 1.0);
        assert_eq!(tick_spacing(0.03, 60.0), 2.0);
        assert_eq!(tick_spacing(0.07, 60.0), 5.0);
        assert_eq!(tick_spacing(0.2, 60.0), 20.0);
        assert_eq!(decimals_for(0.05), 2);
        assert_eq!(decimals_for(20.0), 0);
    }

    #[test]
    fn a_cm_of_travel_moves_by_the_speed() {
        let speed = DragSpeed::Linear { per_cm: 0.5 };
        assert!((travel_in_position(POINTS_PER_CM, speed, 1.0) - 0.5).abs() < 1e-12);
        assert!((travel_in_position(POINTS_PER_CM, speed, 2.0) - 1.0).abs() < 1e-12);
    }
}
