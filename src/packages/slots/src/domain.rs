use crate::{Fit, ResolvedFit, ValueRange, ValueType};
use serde::{Deserialize, Serialize};
use utils::{FloatBits, Result, user_error};

/// The values a numeric slot can ever receive: a guarantee, not an editing
/// hint. A source whose domain already fits plugs in with no clamp.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(try_from = "DomainBounds", into = "DomainBounds")]
pub struct Domain {
    min: Bound,
    max: Bound,
    periodic: bool,
}

// TODO(Slots) bounds as values of the slot's own type (integers for an `Integer`, an `Angle` with its unit) once a `Value` stores its encoding.
/// Compared and hashed by its bits, so equality and hash agree: `-0.0` and
/// `0.0` are two bounds, which costs at worst one more content id.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Bound {
    Unbounded,
    Inclusive(FloatBits<f64>),
    Exclusive(FloatBits<f64>),
}

impl Domain {
    pub const UNBOUNDED: Domain = Domain {
        min: Bound::Unbounded,
        max: Bound::Unbounded,
        periodic: false,
    };

    /// [0, 1].
    pub const UNIT: Domain = Domain {
        min: Bound::inclusive(0.0),
        max: Bound::inclusive(1.0),
        periodic: false,
    };

    /// [0, infinity).
    pub const NON_NEGATIVE: Domain = Domain {
        min: Bound::inclusive(0.0),
        max: Bound::Unbounded,
        periodic: false,
    };

    /// (0, infinity).
    pub const POSITIVE: Domain = Domain {
        min: Bound::exclusive(0.0),
        max: Bound::Unbounded,
        periodic: false,
    };

    /// Errors on a `NaN` bound, or a `min` above `max`.
    pub fn new(min: Bound, max: Bound) -> Result<Self> {
        let (low, high) = (min.value(), max.value());
        if [low, high].into_iter().flatten().any(f64::is_nan) {
            return Err(user_error!("a domain bound is NaN"));
        }
        if let (Some(low), Some(high)) = (low, high)
            && low > high
        {
            return Err(
                user_error!("a domain from {low} to {high} is empty").fix("swap its bounds")
            );
        }
        Ok(Self {
            min,
            max,
            periodic: false,
        })
    }

    pub fn inclusive(min: f64, max: f64) -> Result<Self> {
        Self::new(Bound::inclusive(min), Bound::inclusive(max))
    }

    /// The cycle `[min, max)` (a phase, an angle in turns), `max` the same
    /// value as `min`: what goes past one end comes back at the other - a
    /// value fitted into it (`fit.rs`), a drag on its widget. A mix of two of
    /// its values in code does not go the short way round yet: `coollab::mix`
    /// reads only the encoding's axes. Errors on a `NaN` or infinite end, or
    /// an empty cycle. See
    /// `298-Editing Specs and Periodic Domains.md`.
    pub fn periodic(min: f64, max: f64) -> Result<Self> {
        if !(min.is_finite() && max.is_finite()) {
            return Err(
                user_error!("a cycle from {min} to {max} needs two finite ends")
                    .fix("give both ends of the cycle as numbers"),
            );
        }
        if min >= max {
            return Err(user_error!("a cycle from {min} to {max} is empty").fix("swap its ends"));
        }
        Ok(Self {
            min: Bound::inclusive(min),
            max: Bound::exclusive(max),
            periodic: true,
        })
    }

    pub fn min(&self) -> Bound {
        self.min
    }

    pub fn max(&self) -> Bound {
        self.max
    }

    /// Whether it is a cycle ([`Self::periodic`]).
    pub fn is_periodic(&self) -> bool {
        self.periodic
    }

    /// How a value of `value_type` no wire brings comes into it: wrapped round a
    /// cycle, clamped otherwise ([`Fit::default_for`]). Errors on a
    /// domain holding no value of `value_type`.
    pub fn default_fit(&self, value_type: ValueType) -> Result<ResolvedFit> {
        ResolvedFit::new(Fit::default_for(self), self, value_type)
    }

    /// The values a slot of `value_type` can hold when it declares no domain, or
    /// `None` for a ValueType with no domain at all: only the numeric ValueTypes have
    /// one. A ValueType restricts its domain only where a value outside it would crash (an
    /// `Index`); anything else gets a soft range instead (`SoftRange::of_value_type`): a
    /// `Length` may be negative, a `Percentage` above 1 (120% of its range).
    pub fn of_value_type(value_type: &ValueType) -> Option<Self> {
        match value_type {
            ValueType::Index => Some(Self::NON_NEGATIVE),
            ValueType::Number
            | ValueType::Integer
            | ValueType::Percentage
            | ValueType::SignedPercentage
            | ValueType::Opacity
            | ValueType::Length
            | ValueType::Angle
            | ValueType::SignedDistance
            | ValueType::Frequency
            | ValueType::TimePoint
            | ValueType::Duration
            | ValueType::Depth
            | ValueType::RelativeDepth => Some(Self::UNBOUNDED),
            ValueType::Bool
            | ValueType::Text
            | ValueType::RichText
            | ValueType::Path
            | ValueType::ImageStorage
            | ValueType::Enum
            | ValueType::Event
            | ValueType::Color
            | ValueType::Radiance
            | ValueType::Position2D
            | ValueType::Position3D
            | ValueType::Displacement2D
            | ValueType::Displacement3D
            | ValueType::Direction2D
            | ValueType::Direction3D
            | ValueType::Rotation2D
            | ValueType::Rotation3D
            | ValueType::Size2D
            | ValueType::ImageSize
            | ValueType::Date
            | ValueType::Vector2
            | ValueType::Vector3
            | ValueType::Vector4
            | ValueType::IntVector2
            | ValueType::IntVector3
            | ValueType::IntVector4
            | ValueType::Matrix3
            | ValueType::Matrix4 => None,
        }
    }

    /// Whether both its ends are bounds.
    pub fn is_bounded(&self) -> bool {
        !matches!(self.min, Bound::Unbounded) && !matches!(self.max, Bound::Unbounded)
    }

    /// Its two ends, when it has both, included or not.
    pub fn range(&self) -> Option<ValueRange> {
        Some(ValueRange::new(self.min.value()?, self.max.value()?))
    }

    /// Every value of `other` is in `self`.
    pub fn contains(&self, other: &Domain) -> bool {
        lower_contains(self.min, other.min)
            && lower_contains(self.max.negated(), other.max.negated())
    }
}

/// Whether `outer`, a lower bound, lets through everything `inner` does. An
/// upper bound is a lower one, negated.
fn lower_contains(outer: Bound, inner: Bound) -> bool {
    match (outer, inner) {
        (Bound::Unbounded, _) => true,
        (_, Bound::Unbounded) => false,
        (
            Bound::Inclusive(FloatBits(outer)),
            Bound::Inclusive(FloatBits(inner)) | Bound::Exclusive(FloatBits(inner)),
        ) => outer <= inner,
        (Bound::Exclusive(FloatBits(outer)), Bound::Exclusive(FloatBits(inner))) => outer <= inner,
        (Bound::Exclusive(FloatBits(outer)), Bound::Inclusive(FloatBits(inner))) => outer < inner,
    }
}

impl Bound {
    pub const fn inclusive(value: f64) -> Bound {
        Bound::Inclusive(FloatBits(value))
    }

    pub const fn exclusive(value: f64) -> Bound {
        Bound::Exclusive(FloatBits(value))
    }

    /// Where it bounds, included or not; `None` unbounded.
    pub fn value(self) -> Option<f64> {
        match self {
            Bound::Unbounded => None,
            Bound::Inclusive(FloatBits(value)) | Bound::Exclusive(FloatBits(value)) => Some(value),
        }
    }

    fn negated(self) -> Bound {
        match self {
            Bound::Unbounded => Bound::Unbounded,
            Bound::Inclusive(FloatBits(value)) => Bound::inclusive(-value),
            Bound::Exclusive(FloatBits(value)) => Bound::exclusive(-value),
        }
    }
}

/// The serialized form, checked by [`Domain::new`] or [`Domain::periodic`]
/// when read.
#[derive(Serialize, Deserialize)]
struct DomainBounds {
    min: Bound,
    max: Bound,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    periodic: bool,
}

impl TryFrom<DomainBounds> for Domain {
    type Error = utils::Error;
    fn try_from(bounds: DomainBounds) -> Result<Self> {
        if !bounds.periodic {
            return Domain::new(bounds.min, bounds.max);
        }
        let (Bound::Inclusive(FloatBits(min)), Bound::Exclusive(FloatBits(max))) =
            (bounds.min, bounds.max)
        else {
            return Err(user_error!("a periodic domain is [min, max)")
                .fix("make its min inclusive and its max exclusive"));
        };
        Domain::periodic(min, max)
    }
}

impl From<Domain> for DomainBounds {
    fn from(domain: Domain) -> Self {
        Self {
            min: domain.min,
            max: domain.max,
            periodic: domain.periodic,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EditingSpec;

    fn inclusive(min: f64, max: f64) -> Domain {
        Domain::inclusive(min, max).unwrap()
    }

    #[test]
    fn a_domain_contains_the_ones_inside_it() {
        let unit = inclusive(0.0, 1.0);
        assert!(inclusive(0.0, 10.0).contains(&unit));
        assert!(unit.contains(&unit));
        assert!(!unit.contains(&inclusive(0.0, 10.0)));
        assert!(Domain::UNBOUNDED.contains(&unit));
        assert!(!unit.contains(&Domain::UNBOUNDED));
    }

    #[test]
    fn an_exclusive_end_does_not_contain_the_value_itself() {
        let below_one = Domain::new(Bound::inclusive(0.0), Bound::exclusive(1.0)).unwrap();
        let unit = inclusive(0.0, 1.0);
        assert!(unit.contains(&below_one));
        assert!(!below_one.contains(&unit));
        assert!(below_one.contains(&below_one));
    }

    #[test]
    fn an_empty_or_nan_domain_is_refused() {
        assert!(Domain::inclusive(1.0, 0.0).is_err());
        assert!(Domain::inclusive(f64::NAN, 1.0).is_err());
    }

    /// A `HashSet` of domains must find what compares equal.
    #[test]
    fn equality_and_hash_agree_on_signed_zeros() {
        let zero = Domain::new(Bound::inclusive(0.0), Bound::Unbounded).unwrap();
        let negative_zero = Domain::new(Bound::inclusive(-0.0), Bound::Unbounded).unwrap();
        assert_ne!(zero, negative_zero);
    }

    #[test]
    fn a_value_with_no_wire_wraps_round_a_cycle_and_is_clamped_otherwise() {
        let cycle = Domain::periodic(0.0, 1.0).unwrap();
        assert!((cycle.default_fit(ValueType::Number).unwrap().fitted(1.25) - 0.25).abs() < 1e-12);
        assert!((cycle.default_fit(ValueType::Number).unwrap().fitted(-0.25) - 0.75).abs() < 1e-12);
        let unit = inclusive(0.0, 1.0);
        assert_eq!(
            unit.default_fit(ValueType::Number).unwrap().fitted(1.25),
            1.0
        );
        assert_eq!(
            unit.default_fit(ValueType::Number).unwrap().fitted(-3.0),
            0.0
        );
    }

    #[test]
    fn an_exclusive_end_fits_inside_it() {
        let below_one = Domain::new(Bound::inclusive(0.0), Bound::exclusive(1.0)).unwrap();
        assert!(
            below_one
                .default_fit(ValueType::Number)
                .unwrap()
                .fitted(5.0)
                < 1.0
        );
    }

    #[test]
    fn a_cycle_needs_two_finite_ends_in_order() {
        assert!(Domain::periodic(0.0, f64::INFINITY).is_err());
        assert!(Domain::periodic(1.0, 1.0).is_err());
        assert!(Domain::periodic(f64::NAN, 1.0).is_err());
    }

    #[test]
    fn a_cycle_reads_back_as_written_and_only_as_min_inclusive_max_exclusive() {
        let cycle = Domain::periodic(0.0, 360.0).unwrap();
        let json = serde_json::to_string(&cycle).unwrap();
        assert_eq!(serde_json::from_str::<Domain>(&json).unwrap(), cycle);
        let both_inclusive =
            r#"{"min": {"Inclusive": 0.0}, "max": {"Inclusive": 1.0}, "periodic": true}"#;
        assert!(serde_json::from_str::<Domain>(both_inclusive).is_err());
    }

    #[test]
    fn only_numeric_kinds_have_a_domain() {
        assert_eq!(
            Domain::of_value_type(&ValueType::Number),
            Some(Domain::UNBOUNDED)
        );
        assert_eq!(Domain::of_value_type(&ValueType::Text), None);
    }

    /// A percentage of a range is unbounded: 1.2 is 120% of its range, which its control shows.
    #[test]
    fn a_percentage_is_unbounded_its_range_shown() {
        for percentage in [ValueType::Percentage, ValueType::SignedPercentage] {
            let domain = Domain::of_value_type(&percentage);
            assert_eq!(domain, Some(Domain::UNBOUNDED));
            let shown = EditingSpec::default().display_range(domain.as_ref(), percentage);
            assert_eq!(shown.both_ends(), percentage.percentage_range());
        }
    }
}
