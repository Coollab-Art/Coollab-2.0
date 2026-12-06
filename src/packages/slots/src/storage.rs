//! What an input reading stored data requires of it - which formats, at which resolution - and
//! how a function is laid out once stored ([`GridShape`]).

use crate::{Encoding, Form, Format, Normalisation, SlotId, Stored, ValueType};
use serde::{Deserialize, Serialize};
use utils::{OptionExt, Result, unsupported_error, user_error};

/// What an input needs where it reads stored data, not a value nor a function it composes: a
/// texture it samples or writes, a vertex buffer, a storage buffer. A function wired into it is
/// baked, into one of the formats it allows, at the resolution it says, over the frame grown by
/// its dilation.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct StorageRequirement {
    pub formats: StorageFormats,
    pub resolution: ResolutionSource,
    pub dilation: Dilation,
}

/// How far from the points it is evaluated at an input reads a function baked for it, which the
/// bake covers (`328-Regions.md`).
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Dilation {
    /// At its points only, as a texture binding reads it: the frame its resolution gives.
    AtItsPoints,
    /// As far as another input of the same interface says, a Number in the scene's units each
    /// frame (Push by Image's reach): the frame grown by it, and by every other reader's of the
    /// same bake. What is baked then spans that region, which only a reader of it as a function
    /// reads (`HirReadImageSpan`).
    FromInput(SlotId),
    /// Anywhere: the frame only, which a compile warning says.
    Unbounded,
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
    /// `first`, else one of `others`, best first: what reads memory in a few layouts (a resize's
    /// float formats).
    AnyOf { first: Format, others: Vec<Format> },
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
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize, schemars::JsonSchema)]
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
/// ([`GridShape::of_parameter`]).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum GridShape {
    /// A 2D texture: a function of a `Position2D`.
    Texture2D,
    /// A texture one texel high: a function of one float (a number, a length).
    Texture1D,
}

impl StorageRequirement {
    /// In `formats`, at `resolution`, read at its points only.
    pub fn new(formats: StorageFormats, resolution: ResolutionSource) -> Self {
        Self {
            formats,
            resolution,
            dilation: Dilation::AtItsPoints,
        }
    }

    /// At the producer's own resolution.
    pub fn native(formats: StorageFormats) -> Self {
        Self::new(formats, ResolutionSource::Native)
    }

    /// The formats `storage` allows, where an input requires stored data.
    pub fn formats_of(storage: Option<&Self>) -> Option<&StorageFormats> {
        storage.map(|storage| &storage.formats)
    }
}

impl StorageFormats {
    /// `first`, else any of `others`, best first.
    pub fn any_of(first: Format, others: impl IntoIterator<Item = Format>) -> Self {
        StorageFormats::AnyOf {
            first,
            others: others.into_iter().collect(),
        }
    }

    pub fn allows(&self, format: &Format) -> bool {
        match self {
            StorageFormats::Sampled(sample_type) => sample_type.allows(format),
            StorageFormats::One(one) => one == format,
            StorageFormats::AnyOf { first, others } => first == format || others.contains(format),
        }
    }

    /// The formats it allows that the runtime stores data in, best first: for a sampled texture,
    /// the image formats (`Format::image_formats_best_first`), which a texture is made of.
    pub fn allowed_formats(&self) -> Vec<Format> {
        match self {
            StorageFormats::Sampled(sample_type) => Format::image_formats_best_first()
                .filter(|format| sample_type.allows(format))
                .collect(),
            StorageFormats::One(format) => vec![*format],
            StorageFormats::AnyOf { first, others } => std::iter::once(*first)
                .chain(others.iter().copied())
                .collect(),
        }
    }

    /// The first format it allows that admits `encoding`: what data of it arriving in another
    /// format is baked into. An internal error where none does, which a contract's verification
    /// refuses.
    pub fn first_admitting(&self, encoding: &Encoding) -> Result<Format> {
        (self.allowed_formats().into_iter())
            .find(|format| encoding.admits(format))
            .with_internal_context(|| {
                format!("no format of {self:?}, which an input requires, admits {encoding:?}")
            })
    }
}

impl SampleType {
    pub fn allows(&self, format: &Format) -> bool {
        let at_most_32_bits = format.bits.count() <= 32;
        match self {
            // TODO(Web) a browser lacking `FLOAT32_FILTERABLE`, which every device we open has
            // (`wgpu_context.rs`), excludes `F32` where `filterable`.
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

impl GridShape {
    /// How a function of one parameter of `value_type` is laid out baked: a 2D texture for a
    /// `Position2D`, a texture one texel high for a ValueType a shader holds as one float (a
    /// number, a length, an opacity). A user error for one never baked (a `Text`), unsupported
    /// for one not baked yet (a `Color`'s 3D lookup table, a `Position3D`'s volume, a
    /// `Direction3D`'s sphere, left to their readers).
    pub fn of_parameter(value_type: ValueType) -> Result<GridShape> {
        if value_type == ValueType::Position2D {
            return Ok(GridShape::Texture2D);
        }
        if is_one_float_in_a_shader(value_type) {
            return Ok(GridShape::Texture1D);
        }
        match value_type {
            ValueType::Text | ValueType::RichText | ValueType::Path | ValueType::Event => {
                Err(user_error!(
                    "a function of a {} is never baked: it has no grid of values",
                    value_type.label()
                )
                .fix("wire it into an input taking a function, which calls it"))
            }
            value_type => Err(unsupported_error!(
                "baking a function of a {}",
                value_type.label()
            )),
        }
    }

    /// The grid a function of `form` is laid on: its one parameter's ([`Self::of_parameter`]).
    pub fn of_function(form: &Form) -> Result<GridShape> {
        match form {
            Form::Function { parameters } => match parameters.as_slice() {
                [only] => Self::of_parameter(only.value_type),
                _ => Err(unsupported_error!(
                    "a function of several parameters has no grid"
                )),
            },
            Form::Value | Form::List => Err(unsupported_error!(
                "a single value or a list has no grid of a function"
            )),
        }
    }
}

/// Whether a shader holds a value of `value_type` as one float.
fn is_one_float_in_a_shader(value_type: ValueType) -> bool {
    value_type.component_count() == Some(1)
        && Encoding::of_shader_value(value_type)
            .and_then(|encoding| Stored::of_shader_encoding(encoding).ok())
            .is_some_and(|stored| stored.format() == Format::F32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ValueType a shader holds as one float is laid on a row, whatever it means.
    #[test]
    fn grid_shapes_per_value_type() {
        assert_eq!(
            GridShape::of_parameter(ValueType::Position2D).unwrap(),
            GridShape::Texture2D
        );
        for one_float in [
            ValueType::Number,
            ValueType::Percentage,
            ValueType::Length,
            ValueType::Opacity,
        ] {
            assert_eq!(
                GridShape::of_parameter(one_float).unwrap(),
                GridShape::Texture1D
            );
        }
        for not_baked in [
            ValueType::Color,
            ValueType::Text,
            ValueType::Position3D,
            ValueType::Integer,
        ] {
            assert!(GridShape::of_parameter(not_baked).is_err());
        }
    }

    /// What a `texture_2d<f32>` read through a filtering sampler takes: floats and fractions,
    /// never an integer; a `texture_2d<u32>` unsigned integers only, which no image is stored in.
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
        assert!(unsigned.allows(&Format::U32));
        assert!(unsigned.allowed_formats().is_empty());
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
