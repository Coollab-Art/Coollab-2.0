use crate::TypeKind;
use serde::{Deserialize, Serialize};
use std::hash::{Hash, Hasher};
use utils::{Result, user_error};

/// The values a numeric slot can ever receive: a guarantee, not an editing
/// hint. A source whose domain already fits plugs in with no clamp.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(try_from = "DomainBounds", into = "DomainBounds")]
pub struct Domain {
    min: Bound,
    max: Bound,
}

/// Compared and hashed by its bits, so equality and hash agree: `-0.0` and
/// `0.0` are two bounds, which costs at worst one more content id.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum Bound {
    Unbounded,
    Inclusive(f64),
    Exclusive(f64),
}

impl Domain {
    pub const UNBOUNDED: Domain = Domain {
        min: Bound::Unbounded,
        max: Bound::Unbounded,
    };

    /// Errors on a `NaN` bound, or a `min` above `max`.
    pub fn new(min: Bound, max: Bound) -> Result<Self> {
        let value = |bound: Bound| match bound {
            Bound::Unbounded => None,
            Bound::Inclusive(value) | Bound::Exclusive(value) => Some(value),
        };
        if [value(min), value(max)]
            .into_iter()
            .flatten()
            .any(f64::is_nan)
        {
            return Err(user_error!("a domain bound is NaN"));
        }
        if let (Some(low), Some(high)) = (value(min), value(max))
            && low > high
        {
            return Err(
                user_error!("a domain from {low} to {high} is empty").fix("swap its bounds")
            );
        }
        Ok(Self { min, max })
    }

    pub fn inclusive(min: f64, max: f64) -> Result<Self> {
        Self::new(Bound::Inclusive(min), Bound::Inclusive(max))
    }

    pub fn min(&self) -> Bound {
        self.min
    }

    pub fn max(&self) -> Bound {
        self.max
    }

    /// The restriction a kind carries in itself (`Normalized` in [0, 1]):
    /// the domain of a slot that declares none.
    pub fn of_kind(kind: &TypeKind) -> Self {
        let from = |min: Bound, max: Bound| Self { min, max };
        match kind {
            TypeKind::Normalized | TypeKind::SdrColor => {
                from(Bound::Inclusive(0.0), Bound::Inclusive(1.0))
            }
            TypeKind::SignedNormalized => from(Bound::Inclusive(-1.0), Bound::Inclusive(1.0)),
            TypeKind::Phase => from(Bound::Inclusive(0.0), Bound::Exclusive(1.0)),
            TypeKind::ImageSize => from(Bound::Inclusive(1.0), Bound::Unbounded),
            TypeKind::Size2D => from(Bound::Inclusive(0.0), Bound::Unbounded),
            TypeKind::Number
            | TypeKind::Integer
            | TypeKind::Bool
            | TypeKind::Text
            | TypeKind::RichText
            | TypeKind::Path
            | TypeKind::Enum { .. }
            | TypeKind::Event
            | TypeKind::Color
            | TypeKind::Angle
            | TypeKind::Length
            | TypeKind::Position2D
            | TypeKind::Position3D
            | TypeKind::Displacement2D
            | TypeKind::Direction2D
            | TypeKind::Direction3D
            | TypeKind::Rotation2D
            | TypeKind::Frequency
            | TypeKind::TimePoint
            | TypeKind::Duration
            | TypeKind::Date
            | TypeKind::Depth
            | TypeKind::RelativeDepth
            | TypeKind::Vector2
            | TypeKind::Vector3
            | TypeKind::Vector4
            | TypeKind::IntVector2
            | TypeKind::IntVector3
            | TypeKind::IntVector4
            | TypeKind::Matrix3
            | TypeKind::Matrix4
            | TypeKind::Bundle(_) => Self::UNBOUNDED,
        }
    }

    /// Every value of `other` is in `self`.
    pub fn contains(&self, other: &Domain) -> bool {
        lower_contains(self.min, other.min) && upper_contains(self.max, other.max)
    }
}

fn lower_contains(outer: Bound, inner: Bound) -> bool {
    match (outer, inner) {
        (Bound::Unbounded, _) => true,
        (_, Bound::Unbounded) => false,
        (Bound::Inclusive(outer), Bound::Inclusive(inner) | Bound::Exclusive(inner)) => {
            outer <= inner
        }
        (Bound::Exclusive(outer), Bound::Exclusive(inner)) => outer <= inner,
        (Bound::Exclusive(outer), Bound::Inclusive(inner)) => outer < inner,
    }
}

fn upper_contains(outer: Bound, inner: Bound) -> bool {
    match (outer, inner) {
        (Bound::Unbounded, _) => true,
        (_, Bound::Unbounded) => false,
        (Bound::Inclusive(outer), Bound::Inclusive(inner) | Bound::Exclusive(inner)) => {
            outer >= inner
        }
        (Bound::Exclusive(outer), Bound::Exclusive(inner)) => outer >= inner,
        (Bound::Exclusive(outer), Bound::Inclusive(inner)) => outer > inner,
    }
}

impl Bound {
    fn bits(self) -> (u8, u64) {
        match self {
            Bound::Unbounded => (0, 0),
            Bound::Inclusive(value) => (1, value.to_bits()),
            Bound::Exclusive(value) => (2, value.to_bits()),
        }
    }
}

impl PartialEq for Bound {
    fn eq(&self, other: &Self) -> bool {
        self.bits() == other.bits()
    }
}

impl Eq for Bound {}

impl Hash for Bound {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.bits().hash(state);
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
        let below_one = Domain::new(Bound::Inclusive(0.0), Bound::Exclusive(1.0)).unwrap();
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
        let zero = Domain::new(Bound::Inclusive(0.0), Bound::Unbounded).unwrap();
        let negative_zero = Domain::new(Bound::Inclusive(-0.0), Bound::Unbounded).unwrap();
        assert_ne!(zero, negative_zero);
    }

    #[test]
    fn a_kind_without_a_restriction_is_unbounded() {
        assert_eq!(Domain::of_kind(&TypeKind::Number), Domain::UNBOUNDED);
        assert!(inclusive(0.0, 1.0).contains(&Domain::of_kind(&TypeKind::Normalized)));
    }
}
