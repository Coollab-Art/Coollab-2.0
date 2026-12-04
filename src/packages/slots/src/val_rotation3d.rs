use serde::{Deserialize, Serialize};
use utils::{Result, user_error};

/// A unit quaternion, `x, y, z, w`: an orientation in 3D space. Always of length 1: built by
/// [`Self::new`], which normalizes it, and read through it ([`serde`]'s `try_from`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
#[serde(try_from = "[f64; 4]")]
pub struct Rotation3DValue(#[schemars(with = "[f64; 4]")] pub(crate) glam::DVec4);

impl Rotation3DValue {
    /// No rotation.
    pub const IDENTITY: Self = Self(glam::DVec4::new(0.0, 0.0, 0.0, 1.0));

    /// `quaternion`, normalized. A user error for one of no direction (zero, or not finite),
    /// which turns nothing into a rotation.
    pub fn new(quaternion: glam::DQuat) -> Result<Self> {
        let length = quaternion.length();
        if !length.is_finite() || length == 0.0 {
            return Err(
                user_error!("the rotation {quaternion} is no quaternion of a direction").fix(
                    "write a unit quaternion `[x, y, z, w]`: `[0, 0, 0, 1]` for no rotation",
                ),
            );
        }
        Ok(Self(glam::DVec4::from(quaternion / length)))
    }

    pub fn quaternion(&self) -> glam::DQuat {
        glam::DQuat::from_vec4(self.0)
    }

    /// Its numbers, `x, y, z, w`.
    pub fn components(&self) -> [f64; 4] {
        self.0.to_array()
    }
}

impl TryFrom<[f64; 4]> for Rotation3DValue {
    type Error = utils::Error;
    fn try_from(components: [f64; 4]) -> Result<Self> {
        Self::new(glam::DQuat::from_array(components))
    }
}
