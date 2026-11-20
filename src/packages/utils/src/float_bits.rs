use serde::{Deserialize, Serialize};
use std::hash::{Hash, Hasher};

/// A float compared and hashed by its bits, so equality and hash agree and
/// a type holding one can derive both: `-0.0` and `0.0` differ, a `NaN`
/// equals itself. Serialized as the float it holds.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(transparent)]
#[schemars(transparent)]
pub struct FloatBits<T>(pub T);

/// A float type whose bits `FloatBits` compares.
pub trait Float: Copy {
    type Bits: Eq + Hash;
    fn bits(self) -> Self::Bits;
}

impl Float for f32 {
    type Bits = u32;
    fn bits(self) -> u32 {
        self.to_bits()
    }
}

impl Float for f64 {
    type Bits = u64;
    fn bits(self) -> u64 {
        self.to_bits()
    }
}

impl<T: Float> PartialEq for FloatBits<T> {
    fn eq(&self, other: &Self) -> bool {
        self.0.bits() == other.0.bits()
    }
}

impl<T: Float> Eq for FloatBits<T> {}

impl<T: Float> Hash for FloatBits<T> {
    fn hash<H: Hasher>(&self, hasher: &mut H) {
        self.0.bits().hash(hasher);
    }
}

impl<T> From<T> for FloatBits<T> {
    fn from(value: T) -> Self {
        Self(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Equal by bits, unlike the float: what keeps `Eq` and `Hash` lawful.
    #[test]
    fn floats_compare_by_their_bits() {
        assert_ne!(FloatBits(0.0_f64), FloatBits(-0.0));
        assert_eq!(FloatBits(f32::NAN), FloatBits(f32::NAN));
    }
}
