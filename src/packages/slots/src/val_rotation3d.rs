use serde::{Deserialize, Serialize};

/// A unit quaternion, `x, y, z, w`: an orientation in 3D space.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Rotation3DValue(#[schemars(with = "[f64; 4]")] pub glam::DVec4);

impl Rotation3DValue {
    /// No rotation.
    pub const IDENTITY: Self = Self(glam::DVec4::new(0.0, 0.0, 0.0, 1.0));

    pub fn quaternion(&self) -> glam::DQuat {
        glam::DQuat::from_vec4(self.0)
    }

    pub fn from_quaternion(quaternion: glam::DQuat) -> Self {
        Self(glam::DVec4::from(quaternion))
    }
}
