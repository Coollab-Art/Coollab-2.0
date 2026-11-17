use crate::TypeKind;
use serde::{Deserialize, Serialize};
use std::hash::{Hash, Hasher};

/// The values a slot can ever receive: a guarantee, not an editing hint. A
/// source whose domain already fits plugs in with no clamp.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct Domain {
    pub min: Bound,
    pub max: Bound,
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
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

    pub fn inclusive(min: f64, max: f64) -> Self {
        Self {
            min: Bound::Inclusive(min),
            max: Bound::Inclusive(max),
        }
    }

    /// The restriction a kind carries in itself (`Normalized` in [0, 1]), the
    /// domain of a source that declares none.
    pub fn of_kind(kind: &TypeKind) -> Self {
        match kind {
            TypeKind::Normalized | TypeKind::SdrColor => Self::inclusive(0.0, 1.0),
            TypeKind::SignedNormalized => Self::inclusive(-1.0, 1.0),
            TypeKind::Phase => Self {
                min: Bound::Inclusive(0.0),
                max: Bound::Exclusive(1.0),
            },
            TypeKind::ImageSize => Self {
                min: Bound::Inclusive(1.0),
                max: Bound::Unbounded,
            },
            TypeKind::Size2D => Self {
                min: Bound::Inclusive(0.0),
                max: Bound::Unbounded,
            },
            _ => Self::UNBOUNDED,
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

// A domain is part of a function's content id, so it hashes by its bits:
// `-0.0` and `0.0` give two ids, which costs at worst a recompile.
impl Eq for Domain {}

impl Hash for Domain {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.min.hash(state);
        self.max.hash(state);
    }
}

impl Eq for Bound {}

impl Hash for Bound {
    fn hash<H: Hasher>(&self, state: &mut H) {
        std::mem::discriminant(self).hash(state);
        match self {
            Bound::Unbounded => {}
            Bound::Inclusive(value) | Bound::Exclusive(value) => value.to_bits().hash(state),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_domain_contains_the_ones_inside_it() {
        let unit = Domain::inclusive(0.0, 1.0);
        assert!(Domain::inclusive(0.0, 10.0).contains(&unit));
        assert!(unit.contains(&unit));
        assert!(!unit.contains(&Domain::inclusive(0.0, 10.0)));
        assert!(Domain::UNBOUNDED.contains(&unit));
        assert!(!unit.contains(&Domain::UNBOUNDED));
    }

    /// The edge cases of open and closed ends.
    #[test]
    fn an_exclusive_end_does_not_contain_the_value_itself() {
        let below_one = Domain {
            min: Bound::Inclusive(0.0),
            max: Bound::Exclusive(1.0),
        };
        let unit = Domain::inclusive(0.0, 1.0);
        assert!(unit.contains(&below_one));
        assert!(!below_one.contains(&unit));
        assert!(below_one.contains(&below_one));
    }

    #[test]
    fn a_kind_without_a_restriction_is_unbounded() {
        assert_eq!(Domain::of_kind(&TypeKind::Number), Domain::UNBOUNDED);
        assert!(Domain::inclusive(0.0, 1.0).contains(&Domain::of_kind(&TypeKind::Normalized)));
    }
}
