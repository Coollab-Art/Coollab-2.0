//! What differs in each [`Dimension`] a particle system lives in.

pub use slots::Dimension;
use slots::{AngleUnit, Encoding, FloatWidth};

pub(super) fn vec_encoding(dimension: Dimension) -> Encoding {
    match dimension {
        Dimension::Two => Encoding::Vector2(FloatWidth::F32),
        Dimension::Three => Encoding::Vector3(FloatWidth::F32),
    }
}

/// The WGSL type of a vector of `dimension`, as a kernel's own code writes it: the code of a
/// rule names it by its family instead (`compiler::family_aliases_wgsl`).
pub(super) fn vector_wgsl_type(dimension: Dimension) -> &'static str {
    match dimension {
        Dimension::Two => "vec2<f32>",
        Dimension::Three => "vec3<f32>",
    }
}

pub(super) fn rotation_encoding(dimension: Dimension) -> Encoding {
    match dimension {
        Dimension::Two => Encoding::Rotation2D {
            width: FloatWidth::F32,
            unit: AngleUnit::Radians,
        },
        Dimension::Three => Encoding::Rotation3D(FloatWidth::F32),
    }
}
