//! What an input reading stored data requires of it - which formats, at which resolution - and
//! how a function is laid out once stored ([`GridShape`]).

use crate::{Encoding, Format, Normalisation, SlotId, ValueType};
use serde::{Deserialize, Serialize};
use utils::{OptionExt, Result, unsupported_error, user_error};

/// What an input needs where it reads stored data, not a value nor a function it composes: a
/// texture it samples or writes, a vertex buffer, a storage buffer. A function wired into it is
/// baked, into one of the formats it allows, at the resolution it says.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct StorageRequirement {
    pub formats: StorageFormats,
    pub resolution: ResolutionSource,
}

/// The formats an input reads stored data in: what arrives in another is baked into the first one
/// admitting its encoding.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum StorageFormats {
    /// Any a shader samples as this: what its reflected binding says (`texture_2d<f32>`), so a
    /// reader written in a shader lists no format.
    Sampled(SampleType),
    /// This one: what lays out or writes memory (a storage texture, sort keys).
    One(Format),
    /// One of these, best first, at least one: what reads memory in a few layouts (a resize's
    /// float formats).
    AnyOf(Vec<Format>),
}

/// What a shader's texture binding gives when it is sampled, as WGSL declares it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum SampleType {
    /// `texture_2d<f32>`: floats, and normalised integers read as fractions. `filterable` when
    /// a filtering sampler reads it.
    Float { filterable: bool },
    /// `texture_2d<i32>`.
    Sint,
    /// `texture_2d<u32>`.
    Uint,
    /// `texture_depth_2d`.
    Depth,
}

/// Where the resolution of what is baked for an input comes from.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum ResolutionSource {
    /// The producer's own size (an image file, a video). A function has none: it is baked at the
    /// render size.
    Native,
    /// The size another input of the same interface receives, an `ImageSize` (a resize's target,
    /// Image Pixels' resolution): what arrives is baked straight at it, never resampled twice.
    FromInput(SlotId),
    /// The size of the image being rendered.
    RenderSize,
    /// One texel per footprint its host provides (a particle kernel's), over the region baked:
    /// the same whatever the output's resolution, so a simulation behaves the same at every one.
    HostFootprint,
}

/// How a function is laid out once baked, by the ValueType of its one parameter
/// ([`ValueType::grid_shape`]).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum GridShape {
    /// A 2D texture: a function of a `Position2D`.
    Texture2D,
    /// A texture one texel high: a function of a number.
    Texture1D,
}

impl StorageRequirement {
    /// At the producer's own resolution.
    pub fn native(formats: StorageFormats) -> Self {
        Self {
            formats,
            resolution: ResolutionSource::Native,
        }
    }

    /// The same formats, at `resolution`.
    pub fn at(self, resolution: ResolutionSource) -> Self {
        Self { resolution, ..self }
    }
}

impl StorageFormats {
    /// `first`, else any of `others`, best first.
    pub fn any_of(first: Format, others: impl IntoIterator<Item = Format>) -> Self {
        StorageFormats::AnyOf(std::iter::once(first).chain(others).collect())
    }

    pub fn allows(&self, format: &Format) -> bool {
        match self {
            StorageFormats::Sampled(sample_type) => sample_type.allows(format),
            StorageFormats::One(one) => one == format,
            StorageFormats::AnyOf(formats) => formats.contains(format),
        }
    }

    /// The formats it allows that a texture or a buffer stores, best first.
    pub fn candidates(&self) -> Vec<Format> {
        match self {
            StorageFormats::Sampled(sample_type) => (SAMPLED_CANDIDATES.iter())
                .filter(|format| sample_type.allows(format))
                .copied()
                .collect(),
            StorageFormats::One(format) => vec![*format],
            StorageFormats::AnyOf(formats) => formats.clone(),
        }
    }

    /// The first format it allows that admits `encoding`: what data of it arriving in another
    /// format is baked into. An internal error where none does, which a contract's verification
    /// refuses.
    pub fn first_admitting(&self, encoding: &Encoding) -> Result<Format> {
        (self.candidates().into_iter())
            .find(|format| encoding.admits(format))
            .with_internal_context(|| {
                format!("no format of {self:?}, which an input requires, admits {encoding:?}")
            })
    }
}

/// The formats a sampled texture is stored in, best first: what a bake into a `Sampled` input
/// chooses among.
const SAMPLED_CANDIDATES: [Format; 7] = [
    Format::F16,
    Format::F32,
    Format::UNORM8,
    Format::UNORM16,
    Format::SNORM16,
    Format::I32,
    Format::U32,
];

impl SampleType {
    pub fn allows(&self, format: &Format) -> bool {
        let at_most_32_bits = format.bits.count() <= 32;
        match self {
            // `FLOAT32_FILTERABLE` is a feature every device we open has (`wgpu_context.rs`), so
            // a filtered `f32` texture is one. A browser lacking it would exclude `F32` here.
            SampleType::Float { filterable: _ } => {
                at_most_32_bits
                    && (format.is_float()
                        || format.is_normalised_as(Normalisation::Unorm)
                        || format.is_normalised_as(Normalisation::Snorm)
                        || format.holds_unit_fractions()
                        || format.is_packed_unsigned_float())
            }
            SampleType::Sint => {
                at_most_32_bits && format.is_integer() && !format.is_unsigned_integer()
            }
            SampleType::Uint => at_most_32_bits && format.is_unsigned_integer(),
            SampleType::Depth => *format == Format::F32,
        }
    }
}

impl ValueType {
    /// How a function of one parameter of this ValueType is laid out baked: a 2D texture for a
    /// `Position2D`, a texture one texel high for a number. A user error for one never baked (a
    /// `Text`), unsupported for one not baked yet (a `Color`'s 3D lookup table, a `Position3D`'s
    /// volume, a `Direction3D`'s sphere, left to their readers).
    pub fn grid_shape(self) -> Result<GridShape> {
        match self {
            ValueType::Position2D => Ok(GridShape::Texture2D),
            ValueType::Number | ValueType::Percentage | ValueType::Duration => {
                Ok(GridShape::Texture1D)
            }
            ValueType::Text | ValueType::RichText | ValueType::Path | ValueType::Event => {
                Err(user_error!(
                    "a function of a {} is never baked: it has no grid of values",
                    self.label()
                ))
            }
            ValueType::Integer
            | ValueType::Index
            | ValueType::SignedPercentage
            | ValueType::Opacity
            | ValueType::Bool
            | ValueType::Enum
            | ValueType::Color
            | ValueType::Radiance
            | ValueType::Angle
            | ValueType::Length
            | ValueType::SignedDistance
            | ValueType::Position3D
            | ValueType::Displacement2D
            | ValueType::Displacement3D
            | ValueType::Direction2D
            | ValueType::Direction3D
            | ValueType::Rotation2D
            | ValueType::Rotation3D
            | ValueType::Frequency
            | ValueType::Size2D
            | ValueType::ImageSize
            | ValueType::ImageStorage
            | ValueType::TimePoint
            | ValueType::Date
            | ValueType::Depth
            | ValueType::RelativeDepth
            | ValueType::Vector2
            | ValueType::Vector3
            | ValueType::Vector4
            | ValueType::IntVector2
            | ValueType::IntVector3
            | ValueType::IntVector4
            | ValueType::Matrix3
            | ValueType::Matrix4 => Err(unsupported_error!(
                "baking a function of a {}",
                self.label()
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_shapes_per_value_type() {
        assert_eq!(
            ValueType::Position2D.grid_shape().unwrap(),
            GridShape::Texture2D
        );
        for number_like in [
            ValueType::Number,
            ValueType::Percentage,
            ValueType::Duration,
        ] {
            assert_eq!(number_like.grid_shape().unwrap(), GridShape::Texture1D);
        }
        assert!(ValueType::Color.grid_shape().is_err());
        assert!(ValueType::Text.grid_shape().is_err());
        assert!(ValueType::Position3D.grid_shape().is_err());
    }

    /// What a `texture_2d<f32>` read through a filtering sampler takes: floats and fractions,
    /// never an integer; a `texture_2d<u32>` unsigned integers only.
    #[test]
    fn a_sampled_requirement_allows_what_its_binding_reads() {
        let float = StorageFormats::Sampled(SampleType::Float { filterable: true });
        for format in [Format::F16, Format::F32, Format::UNORM8, Format::UNORM16] {
            assert!(float.allows(&format), "{format:?}");
        }
        for format in [Format::I32, Format::U32, Format::U8, Format::F64] {
            assert!(!float.allows(&format), "{format:?}");
        }
        let unsigned = StorageFormats::Sampled(SampleType::Uint);
        assert_eq!(unsigned.candidates(), vec![Format::U32]);
        for format in [Format::F16, Format::F32, Format::UNORM8, Format::I32] {
            assert!(!unsigned.allows(&format), "{format:?}");
        }
    }

    /// Data of an encoding none of its formats admits has nothing to be baked into.
    #[test]
    fn the_format_baked_into_admits_the_encoding() {
        let float = StorageFormats::Sampled(SampleType::Float { filterable: false });
        assert_eq!(
            float.first_admitting(&Encoding::SignedDistance).unwrap(),
            Format::F16
        );
        let keys = StorageFormats::One(Format::U32);
        assert!(keys.first_admitting(&Encoding::SignedDistance).is_err());
    }
}
