use crate::TypeKind;
use crate::ValueRange;
use serde::{Deserialize, Serialize};
use utils::{FloatBits, Result, user_error};

/// The values a numeric slot can ever receive: a guarantee, not an editing
/// hint. A source whose domain already fits plugs in with no clamp.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(try_from = "DomainBounds", into = "DomainBounds")]
pub struct Domain {
    min: Bound,
    max: Bound,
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
    };

    /// [0, 1].
    pub const UNIT: Domain = Domain {
        min: Bound::inclusive(0.0),
        max: Bound::inclusive(1.0),
    };

    /// [0, infinity).
    pub const NON_NEGATIVE: Domain = Domain {
        min: Bound::inclusive(0.0),
        max: Bound::Unbounded,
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
        Ok(Self { min, max })
    }

    pub fn inclusive(min: f64, max: f64) -> Result<Self> {
        Self::new(Bound::inclusive(min), Bound::inclusive(max))
    }

    pub fn min(&self) -> Bound {
        self.min
    }

    pub fn max(&self) -> Bound {
        self.max
    }

    /// The values a slot of `kind` can hold when it declares no domain, or
    /// `None` for a kind with no domain at all: only the numeric kinds have
    /// one. Some carry a restriction in themselves (`Normalized` in [0, 1]).
    pub fn of_kind(kind: &TypeKind) -> Option<Self> {
        let from = |min: Bound, max: Bound| Some(Self { min, max });
        match kind {
            TypeKind::Normalized => Some(Self::UNIT),
            TypeKind::SignedNormalized => from(Bound::inclusive(-1.0), Bound::inclusive(1.0)),
            TypeKind::Phase => from(Bound::inclusive(0.0), Bound::exclusive(1.0)),
            TypeKind::Number
            | TypeKind::Integer
            | TypeKind::Angle
            | TypeKind::Length
            | TypeKind::Frequency
            | TypeKind::TimePoint
            | TypeKind::Duration
            | TypeKind::Depth
            | TypeKind::RelativeDepth => Some(Self::UNBOUNDED),
            TypeKind::Bool
            | TypeKind::Text
            | TypeKind::RichText
            | TypeKind::Path
            | TypeKind::ImageEncoding
            | TypeKind::Enum
            | TypeKind::Event
            | TypeKind::SdrColor
            | TypeKind::Color
            | TypeKind::Position2D
            | TypeKind::Position3D
            | TypeKind::Displacement2D
            | TypeKind::Direction2D
            | TypeKind::Direction3D
            | TypeKind::Rotation2D
            | TypeKind::Size2D
            | TypeKind::ImageSize
            | TypeKind::Date
            | TypeKind::Vector2
            | TypeKind::Vector3
            | TypeKind::Vector4
            | TypeKind::IntVector2
            | TypeKind::IntVector3
            | TypeKind::IntVector4
            | TypeKind::Matrix3
            | TypeKind::Matrix4 => None,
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

/// The serialized form, checked by [`Domain::new`] when read.
#[derive(Serialize, Deserialize)]
struct DomainBounds {
    min: Bound,
    max: Bound,
}

impl TryFrom<DomainBounds> for Domain {
    type Error = utils::Error;
    fn try_from(bounds: DomainBounds) -> Result<Self> {
        Domain::new(bounds.min, bounds.max)
    }
}

impl From<Domain> for DomainBounds {
    fn from(domain: Domain) -> Self {
        Self {
            min: domain.min,
            max: domain.max,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn only_numeric_kinds_have_a_domain() {
        assert_eq!(Domain::of_kind(&TypeKind::Number), Some(Domain::UNBOUNDED));
        assert_eq!(
            Domain::of_kind(&TypeKind::Normalized),
            Some(inclusive(0.0, 1.0))
        );
        assert_eq!(Domain::of_kind(&TypeKind::Text), None);
    }
}
