use serde::{Deserialize, Serialize};
use std::hash::{Hash, Hasher};
use utils::{Error, Result, user_error};

/// What a render size is multiplied by: the user's trade of an image for speed, a UiNode's or a
/// scene's. Finite and greater than 0, as a size of 0 would crash; past 1 it supersamples.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(try_from = "f64", into = "f64")]
pub struct ResolutionScale(f64);

impl ResolutionScale {
    /// The render size as it is.
    pub const ONE: Self = Self(1.);

    /// A user error for a scale that is not finite and greater than 0.
    pub fn new(scale: f64) -> Result<Self> {
        if !(scale.is_finite() && scale > 0.) {
            return Err(user_error!("a resolution scale of {scale}")
                .fix("give a resolution scale greater than 0%"));
        }
        Ok(Self(scale))
    }

    pub fn get(self) -> f64 {
        self.0
    }

    pub fn is_one(self) -> bool {
        self == Self::ONE
    }

    /// A quarter of the pixels. Refused where half is no scale, too small to be greater than 0.
    pub fn halved(self) -> Result<Self> {
        Self::new(self.0 / 2.)
    }

    /// This scale applied over `outer`: a UiNode's within its scene's. Refused where the product
    /// is no scale, too large to be finite.
    pub fn within(self, outer: Self) -> Result<Self> {
        Self::new(self.0 * outer.0)
    }
}

impl Default for ResolutionScale {
    fn default() -> Self {
        Self::ONE
    }
}

/// Never NaN, so equal to itself.
impl Eq for ResolutionScale {}

impl Hash for ResolutionScale {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.to_bits().hash(state);
    }
}

impl TryFrom<f64> for ResolutionScale {
    type Error = Error;

    fn try_from(scale: f64) -> Result<Self> {
        Self::new(scale)
    }
}

impl From<ResolutionScale> for f64 {
    fn from(scale: ResolutionScale) -> Self {
        scale.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scale_is_finite_and_greater_than_zero() {
        for refused in [0., -0.5, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(ResolutionScale::new(refused).is_err(), "{refused}");
        }
        assert!(ResolutionScale::new(2.).is_ok());
        assert!(serde_json::from_str::<ResolutionScale>("0").is_err());
        assert_eq!(
            serde_json::from_str::<ResolutionScale>("0.5")
                .unwrap()
                .get(),
            0.5
        );
    }

    #[test]
    fn a_product_too_large_to_be_finite_is_refused() {
        let huge = ResolutionScale::new(f64::MAX).unwrap();
        assert!(huge.within(huge).is_err());
    }
}
