//! What differs in each [`Dimension`] a particle system lives in.

pub use slots::Dimension;
use slots::{AngleUnit, Encoding, FloatWidth};

/// The names [`aliases_wgsl`] declares.
pub(super) const ALIASES: [&str; 2] = ["Vec", "Rotation"];

/// The WGSL declaring the aliases rules are written against, `Vec` and `Rotation` (an angle in
/// radians in 2D, a quaternion in 3D), in `dimension`.
pub fn aliases_wgsl(dimension: Dimension) -> &'static str {
    match dimension {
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

pub(super) fn vec_encoding(dimension: Dimension) -> Encoding {
    match dimension {
        Dimension::Two => Encoding::Vector2(FloatWidth::F32),
        Dimension::Three => Encoding::Vector3(FloatWidth::F32),
    }
}

pub(super) fn rotation_encoding(dimension: Dimension) -> Encoding {
    match dimension {
        Dimension::Two => Encoding::Rotation2D {
            width: FloatWidth::F32,
            unit: AngleUnit::Radians,
        },
        // A quaternion, which has no unit.
        Dimension::Three => Encoding::Vector4(FloatWidth::F32),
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
