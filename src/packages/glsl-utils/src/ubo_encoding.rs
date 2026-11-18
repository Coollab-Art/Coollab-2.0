//! How a `Value` is encoded as a uniform-block field: the [`Encoding`] the
//! field is declared with, plus the preamble line needed when the shader body's
//! type differs from the stored one.

use slots::prelude::*;
use slots::{Encoding, FloatWidth, IntWidth, TimeEncoding};
use utils::Result;
use utils::internal_error;

pub struct UboEncoding {
    pub stored_as: Encoding,
    /// `(glsl_type_seen_by_the_shader_body, expression_rebuilding_it)`, where
    /// `{name}` stands for the stored field's name. `None` when the body sees
    /// exactly `stored_as`. See `40-Bool Input Global Variable.md`.
    pub logical_override: Option<(&'static str, &'static str)>,
}

/// The encoding of a value of the type `value_type` describes. Errors for a
/// CPU-only value (a string, a path), which has no GLSL encoding at all.
pub fn ubo_encoding(value_type: &ValueMetadata) -> Result<UboEncoding> {
    let stored = |stored_as| UboEncoding {
        stored_as,
        logical_override: None,
    };
    Ok(match value_type {
        ValueMetadata::Number(_)
        | ValueMetadata::Normalized(_)
        | ValueMetadata::SignedNormalized(_)
        | ValueMetadata::Angle(_)
        | ValueMetadata::Phase(_)
        | ValueMetadata::Length(_)
        | ValueMetadata::Rotation2D(_)
        | ValueMetadata::Depth(_)
        | ValueMetadata::RelativeDepth(_) => stored(Encoding::Number(FloatWidth::F32)),
        ValueMetadata::Frequency(_) => stored(Encoding::Frequency(FloatWidth::F32)),
        // In seconds, as GLSL formats read a time.
        ValueMetadata::TimePoint(_) => {
            stored(Encoding::TimePoint(TimeEncoding::Seconds(FloatWidth::F32)))
        }
        ValueMetadata::Duration(_) => {
            stored(Encoding::Duration(TimeEncoding::Seconds(FloatWidth::F32)))
        }
        ValueMetadata::Integer(_) | ValueMetadata::Enum(_) => {
            stored(Encoding::Integer(IntWidth::I32))
        }
        ValueMetadata::Vector2(_)
        | ValueMetadata::Position2D(_)
        | ValueMetadata::Displacement2D(_)
        | ValueMetadata::Direction2D(_)
        | ValueMetadata::Size2D(_) => stored(Encoding::Vector2(FloatWidth::F32)),
        ValueMetadata::Vector3(_)
        | ValueMetadata::Position3D(_)
        | ValueMetadata::Direction3D(_) => stored(Encoding::Vector3(FloatWidth::F32)),
        ValueMetadata::Vector4(_)
        | ValueMetadata::Color(_)
        | ValueMetadata::SdrColor(_)
        | ValueMetadata::Date(_) => stored(Encoding::Vector4(FloatWidth::F32)),
        ValueMetadata::ImageSize(_) | ValueMetadata::IntVector2(_) => {
            stored(Encoding::IntVector2(IntWidth::I32))
        }
        ValueMetadata::IntVector3(_) => stored(Encoding::IntVector3(IntWidth::I32)),
        ValueMetadata::IntVector4(_) => stored(Encoding::IntVector4(IntWidth::I32)),
        ValueMetadata::Matrix3(_) => stored(Encoding::Matrix3(FloatWidth::F32)),
        ValueMetadata::Matrix4(_) => stored(Encoding::Matrix4(FloatWidth::F32)),
        // GLSL forbids `bool` in a uniform block, so store a uint and rebuild.
        // TODO(PinSemantic) a `Bool` slot with the `u32` encoding, once the pass's
        // reflected uniform pin can say so: reflection only sees a `uint`, an
        // `Integer`, so the bool is converted to one first.
        ValueMetadata::Bool(_) | ValueMetadata::Event(_) => UboEncoding {
            stored_as: Encoding::Integer(IntWidth::U32),
            logical_override: Some(("bool", "({name} != 0u)")),
        },
        ValueMetadata::Text(_)
        | ValueMetadata::RichText(_)
        | ValueMetadata::Path(_)
        | ValueMetadata::ImageEncoding(_) => {
            return Err(internal_error!(
                "a {} value is CPU-only and cannot be a uniform buffer field",
                value_type.variant_name()
            ));
        }
    })
}
