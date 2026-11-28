//! The space a particle system lives in, and what differs in each.

use slots::{AngleUnit, Encoding, FloatWidth};

/// The space a particle system lives in. Rules are written against the aliases `Vec` and
/// `Rotation`, which each dimension binds.
#[derive(
    Clone, Copy, PartialEq, Eq, Hash, Debug, strum::EnumIter, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Dimension {
    Two,
    Three,
}

/// The names [`Dimension::aliases_wgsl`] declares.
pub(super) const ALIASES: [&str; 2] = ["Vec", "Rotation"];

impl Dimension {
    /// What a user calls it: "2D", "3D".
    pub fn label(self) -> &'static str {
        match self {
            Dimension::Two => "2D",
            Dimension::Three => "3D",
        }
    }

    /// The WGSL declaring `Vec` and `Rotation` (an angle in radians in 2D, a quaternion in 3D).
    pub fn aliases_wgsl(self) -> &'static str {
        match self {
            Dimension::Two => {
                r"alias Vec = vec2<f32>;
alias Rotation = f32;
"
            }
            Dimension::Three => {
                r"alias Vec = vec3<f32>;
alias Rotation = vec4<f32>;
"
            }
        }
    }

    pub(super) fn vec_encoding(self) -> Encoding {
        match self {
            Dimension::Two => Encoding::Vector2(FloatWidth::F32),
            Dimension::Three => Encoding::Vector3(FloatWidth::F32),
        }
    }

    pub(super) fn rotation_encoding(self) -> Encoding {
        match self {
            Dimension::Two => Encoding::Rotation2D {
                width: FloatWidth::F32,
                unit: AngleUnit::Radians,
            },
            // A quaternion, which has no unit.
            Dimension::Three => Encoding::Vector4(FloatWidth::F32),
        }
    }
}

/// One `T` per dimension.
#[derive(Clone, PartialEq, Debug)]
pub struct PerDimension<T> {
    pub two: T,
    pub three: T,
}

impl<T> PerDimension<T> {
    /// The `T` of each dimension, as `of` gives it.
    pub fn new(mut of: impl FnMut(Dimension) -> T) -> Self {
        Self {
            two: of(Dimension::Two),
            three: of(Dimension::Three),
        }
    }

    /// The same `T` in each dimension.
    pub fn same(value: T) -> Self
    where
        T: Clone,
    {
        Self::new(|_| value.clone())
    }

    pub fn get(&self, dimension: Dimension) -> &T {
        match dimension {
            Dimension::Two => &self.two,
            Dimension::Three => &self.three,
        }
    }
}
