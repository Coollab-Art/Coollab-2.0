use super::{AlphaEncoding, Bits, ColorRange, ColorSpace, Encoding, Format, Normalisation, Scalar};
use crate::{StorageFormats, ValueType};
use serde::{Deserialize, Serialize};
use utils::{OptionExt, Result, ResultExt, internal_error, unsupported_error};

/// Stored data's description - an image's texels, a buffer's elements, a vertex attribute: what
/// its numbers mean and how they sit in memory, a pair its encoding admits (`Encoding::admits`),
/// which every way of building one checks. Whoever makes storage says what it holds: no meaning
/// is ever recovered from a format (`325-Encodings and Formats.md`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(try_from = "StoredParts", into = "StoredParts")]
pub struct Stored {
    encoding: Encoding,
    format: Format,
}

/// What a value is known to hold: an encoding alone for a single value, held in its holder's
/// format (the CPU's, a shader's), or a stored description for data.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Held {
    Value(Encoding),
    Stored(Stored),
}

const SRGB_IN_RANGE: ColorSpace = ColorSpace::Srgb {
    range: ColorRange::InRange,
};

impl Stored {
    /// An sRGB colour in [0, 1] in 8-bit unorm with premultiplied alpha: what egui blends.
    pub const SRGB_U8_PREMULTIPLIED: Stored = Stored::admitted(
        Encoding::color(SRGB_IN_RANGE, AlphaEncoding::Premultiplied),
        Format::UNORM8,
    );
    /// An sRGB colour in [0, 1] in 8-bit unorm with straight alpha: what a PNG holds.
    pub const SRGB_U8_STRAIGHT: Stored =
        Stored::admitted(Encoding::SRGB_STRAIGHT_IN_RANGE, Format::UNORM8);
    /// sRGB in [0, 1] as `f64`s, without alpha: a Table's colour column.
    pub const SRGB_F64_OPAQUE: Stored = Stored::admitted(
        Encoding::color(SRGB_IN_RANGE, AlphaEncoding::Opaque),
        Format::F64,
    );
    /// sRGB in [0, 1] as `f64`s, with straight alpha: a Table's colour column.
    pub const SRGB_F64_STRAIGHT: Stored =
        Stored::admitted(Encoding::SRGB_STRAIGHT_IN_RANGE, Format::F64);
    /// A colour as a `ColorValue` holds it, in its `f32`s: sRGB with straight alpha, past 1
    /// where it is.
    pub const COLOR_VALUE: Stored = Stored::admitted(
        Encoding::color(
            ColorSpace::Srgb {
                range: ColorRange::Overshoot,
            },
            AlphaEncoding::Straight,
        ),
        Format::F32,
    );
    /// Plain numbers in each format a buffer's elements are laid out in: a Table's 64-bit
    /// columns, a shader's 32-bit arrays.
    pub const NUMBER_F32: Stored = Stored::admitted(Encoding::Number, Format::F32);
    pub const NUMBER_F64: Stored = Stored::admitted(Encoding::Number, Format::F64);
    pub const INTEGER_I32: Stored = Stored::admitted(Encoding::Integer, Format::I32);
    pub const INTEGER_I64: Stored = Stored::admitted(Encoding::Integer, Format::I64);
    pub const INTEGER_U32: Stored = Stored::admitted(Encoding::Integer, Format::U32);
    pub const VECTOR2_F32: Stored = Stored::admitted(Encoding::Vector2, Format::F32);
    pub const VECTOR2_F64: Stored = Stored::admitted(Encoding::Vector2, Format::F64);
    pub const VECTOR3_F64: Stored = Stored::admitted(Encoding::Vector3, Format::F64);
    pub const VECTOR4_F32: Stored = Stored::admitted(Encoding::Vector4, Format::F32);
    pub const VECTOR4_F64: Stored = Stored::admitted(Encoding::Vector4, Format::F64);
    pub const INT_VECTOR2_I32: Stored = Stored::admitted(Encoding::IntVector2, Format::I32);
    pub const INT_VECTOR2_U32: Stored = Stored::admitted(Encoding::IntVector2, Format::U32);
    pub const INT_VECTOR4_I32: Stored = Stored::admitted(Encoding::IntVector4, Format::I32);
    pub const INT_VECTOR4_U32: Stored = Stored::admitted(Encoding::IntVector4, Format::U32);
    /// A truth value in a byte, a Table's.
    pub const BOOL_U8: Stored = Stored::admitted(Encoding::Bool, Format::U8);

    /// `encoding` stored as `format`, a user error where `encoding` doesn't admit it.
    pub fn new(encoding: Encoding, format: Format) -> Result<Stored> {
        encoding.verify_admits(&format)?;
        Ok(Stored { encoding, format })
    }

    /// A pair our code fixes, for a constant: in a `const` item or a `const { }` block, a pair
    /// `encoding` doesn't admit fails the build.
    #[expect(
        clippy::panic,
        reason = "for constants, evaluated by the build: a refused pair is a compile error"
    )]
    pub const fn admitted(encoding: Encoding, format: Format) -> Stored {
        if !encoding.admits(&format) {
            panic!("a constant pair its encoding doesn't admit");
        }
        Stored { encoding, format }
    }

    /// The description images of `Color` are worked on in: linear, overshooting, in 16-bit
    /// floats.
    pub const fn working_color(alpha: AlphaEncoding) -> Stored {
        Stored {
            encoding: Encoding::linear_color(alpha),
            format: Format::WORKING_IMAGE,
        }
    }

    /// A linear colour as a shader computes it, in 32-bit floats: what a buffer of colours a
    /// kernel writes holds.
    pub const fn shader_color(alpha: AlphaEncoding) -> Stored {
        Stored {
            encoding: Encoding::linear_color(alpha),
            format: Format::F32,
        }
    }

    /// The description images of `Radiance` are worked on in: relative to the reference white,
    /// in 16-bit floats.
    pub const fn working_radiance(alpha: AlphaEncoding) -> Stored {
        Stored {
            encoding: Encoding::relative_radiance(alpha),
            format: Format::WORKING_IMAGE,
        }
    }

    /// A shader's value in `encoding`, in the 32-bit format a shader holds it in: a float, else
    /// a signed integer, else an unsigned one (a truth value, as a uniform block forbids
    /// `bool`). An unsupported error for an encoding no 32-bit format holds.
    pub fn of_shader_encoding(encoding: Encoding) -> Result<Stored> {
        let format = [Format::F32, Format::I32, Format::U32]
            .into_iter()
            .find(|format| encoding.admits(format))
            .ok_or_else(|| unsupported_error!("a shader value of {encoding:?}"))?;
        Ok(Stored { encoding, format })
    }

    /// What a function computing `encoding` is baked into, for a reader storing it in `formats`
    /// (`None`: any): a colour or a radiance in the format images of them are worked on
    /// (`Format::WORKING_IMAGE`); anything else
    /// as a shader computes it (`of_shader_encoding`: a number, a signed distance in 32-bit
    /// floats) - else the first format `formats` allows admitting it. Never a format of another
    /// meaning: a signed distance is no colour.
    pub fn baked(encoding: Encoding, formats: Option<&StorageFormats>) -> Result<Stored> {
        let own = if encoding.value_type().is_color() {
            Stored::new(encoding, Format::WORKING_IMAGE)?
        } else {
            Stored::of_shader_encoding(encoding)?
        };
        match formats {
            Some(formats) if !formats.allows(&own.format) => Ok(Stored {
                encoding,
                format: formats.first_admitting(&encoding)?,
            }),
            Some(_) | None => Ok(own),
        }
    }

    /// The shader's value of `value_type`, for a ValueType whose encoding has no choice
    /// (`Encoding::of_shader_value`).
    pub fn of_shader_value(value_type: ValueType) -> Result<Stored> {
        let encoding = Encoding::of_shader_value(value_type)
            .with_internal_context(|| format!("a shader value of {value_type:?}"))?;
        Stored::of_shader_encoding(encoding)
    }

    pub const fn encoding(&self) -> Encoding {
        self.encoding
    }

    pub const fn format(&self) -> Format {
        self.format
    }

    pub fn value_type(&self) -> ValueType {
        self.encoding.value_type()
    }

    /// The same data's numbers read in `encoding`, in the same format: an internal error where
    /// `encoding` doesn't admit it.
    pub fn with_encoding(&self, encoding: Encoding) -> Result<Stored> {
        Stored::new(encoding, self.format).internal_context("relabelling stored data")
    }

    /// `encoding` in the format of this data where `encoding` admits it, else in the float format
    /// holding it (`Format::float_to_convert_into`): what a conversion into `encoding` writes,
    /// which keeps a 16-bit image's precision without widening an 8-bit one more than its new
    /// meaning needs.
    pub fn converted_to(&self, encoding: Encoding) -> Result<Stored> {
        if encoding.admits(&self.format) {
            return Ok(Stored {
                encoding,
                format: self.format,
            });
        }
        Stored::new(encoding, self.format.float_to_convert_into())
            .internal_context("storing a conversion's result")
    }

    /// What a conversion into `encoding` writes, data `arriving` (`None`: known only at runtime)
    /// read by an input storing it in `formats`: in the arriving format where `formats` allows it
    /// and `encoding` admits it, else in the first format `formats` allows admitting it, else
    /// as `converted_to` writes it, else - nothing known of what arrives - in the working image
    /// format or the first image format admitting it. An internal error where no format of
    /// `formats` admits `encoding`.
    pub fn conversion_target(
        encoding: Encoding,
        arriving: Option<&Stored>,
        formats: Option<&StorageFormats>,
    ) -> Result<Stored> {
        if let Some(arriving) = arriving
            && formats.is_none_or(|formats| formats.allows(&arriving.format))
            && encoding.admits(&arriving.format)
        {
            return Ok(Stored {
                encoding,
                format: arriving.format,
            });
        }
        if let Some(formats) = formats {
            return Ok(Stored {
                encoding,
                format: formats.first_admitting(&encoding)?,
            });
        }
        if let Some(arriving) = arriving {
            return arriving.converted_to(encoding);
        }
        Format::image_formats_best_first()
            .find(|format| encoding.admits(format))
            .map(|format| Stored { encoding, format })
            .with_internal_context(|| format!("no image format admits {encoding:?}"))
    }

    /// Whether this data is data in `other`, bit for bit: an encoding holding as `other`'s
    /// (`Encoding::holds_as`), in the same format.
    pub fn holds_as(&self, other: &Stored) -> bool {
        self.format == other.format && self.encoding.holds_as(&other.encoding)
    }

    /// The `Color` description a shader renders the images into: the widest format - a float one
    /// beating a unorm one, 16 bits beating 8 -, overshooting where any of them does. Errs
    /// (internal) on none, a non-`Color`, or descriptions disagreeing on their space or alpha.
    /// See `294-Declared Image Kinds and the Encoding Join.md`.
    pub fn join(stored: impl IntoIterator<Item = Stored>) -> Result<Stored> {
        let mut joined: Option<(ColorSpace, AlphaEncoding, Format)> = None;
        for each in stored {
            let Encoding::Color { space, alpha } = each.encoding else {
                return Err(internal_error!(
                    "joining {each:?}: only `Color` encodings join"
                ));
            };
            joined = Some(match joined {
                None => (space, alpha, each.format),
                Some((joined_space, joined_alpha, joined_format)) => {
                    if (space.id(), alpha) != (joined_space.id(), joined_alpha) {
                        return Err(internal_error!(
                            "joining {each:?} with {joined_space:?} and {joined_alpha:?}: joined encodings agree on their space and alpha"
                        ));
                    }
                    let space = match (space.range(), joined_space.range()) {
                        (Some(ColorRange::InRange), Some(ColorRange::InRange)) | (None, None) => {
                            space
                        }
                        (Some(ColorRange::Overshoot), _) | (_, Some(ColorRange::Overshoot)) => {
                            space.with_range(ColorRange::Overshoot)
                        }
                        (Some(ColorRange::InRange), None) | (None, Some(ColorRange::InRange)) => {
                            return Err(internal_error!(
                                "{space:?} and {joined_space:?}, one space, promise unlike ranges"
                            ));
                        }
                    };
                    (space, alpha, wider_format(joined_format, each.format))
                }
            });
        }
        let (space, alpha, format) = joined.internal_context("joining no encoding")?;
        Stored::new(Encoding::color(space, alpha), format)
            .internal_context("joining colour encodings")
    }
}

/// The wider of two colour formats, for `Stored::join`: a float beats a unorm, more bits beat
/// fewer.
fn wider_format(first: Format, second: Format) -> Format {
    match (first.is_float(), second.is_float()) {
        (true, false) => first,
        (false, true) => second,
        (true, true) => Format::plain(
            Scalar::Float,
            first.bits.max(second.bits),
            Normalisation::None,
        ),
        (false, false) => Format::plain(
            Scalar::Uint,
            first.bits.max(second.bits).min(Bits::Sixteen),
            Normalisation::Unorm,
        ),
    }
}

/// How a `Stored` is written in a file: its two halves, checked when read.
#[derive(Serialize, Deserialize)]
struct StoredParts {
    encoding: Encoding,
    format: Format,
}

impl TryFrom<StoredParts> for Stored {
    type Error = utils::Error;

    fn try_from(parts: StoredParts) -> Result<Self> {
        Stored::new(parts.encoding, parts.format)
    }
}

impl From<Stored> for StoredParts {
    fn from(stored: Stored) -> Self {
        StoredParts {
            encoding: stored.encoding,
            format: stored.format,
        }
    }
}

impl Held {
    pub fn encoding(&self) -> Encoding {
        match self {
            Held::Value(encoding) => *encoding,
            Held::Stored(stored) => stored.encoding(),
        }
    }

    /// Its format, for stored data.
    pub fn format(&self) -> Option<Format> {
        match self {
            Held::Value(_) => None,
            Held::Stored(stored) => Some(stored.format()),
        }
    }

    pub fn stored(&self) -> Option<Stored> {
        match self {
            Held::Value(_) => None,
            Held::Stored(stored) => Some(*stored),
        }
    }

    pub fn value_type(&self) -> ValueType {
        self.encoding().value_type()
    }

    /// Whether what it holds is what `other` holds, number for number (`Encoding::holds_as`),
    /// and bit for bit where both are stored.
    pub fn holds_as(&self, other: &Held) -> bool {
        match (self, other) {
            (Held::Stored(stored), Held::Stored(other)) => stored.holds_as(other),
            _ => self.encoding().holds_as(&other.encoding()),
        }
    }

    /// The same, of `encoding` instead: in the same format where stored, converted into the
    /// format holding it where `encoding` doesn't admit its own (`Stored::converted_to`).
    pub fn converted_to(&self, encoding: Encoding) -> Result<Held> {
        Ok(match self {
            Held::Value(_) => Held::Value(encoding),
            Held::Stored(stored) => Held::Stored(stored.converted_to(encoding)?),
        })
    }
}

impl From<Stored> for Held {
    fn from(stored: Stored) -> Self {
        Held::Stored(stored)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn srgb(range: ColorRange, format: Format) -> Stored {
        Stored::new(
            Encoding::color(ColorSpace::Srgb { range }, AlphaEncoding::Straight),
            format,
        )
        .unwrap()
    }

    /// The join is the widest format, 16 bits beating 8, overshooting where an input does.
    #[test]
    fn a_join_is_the_widest_format_and_overshoots_where_an_input_does() {
        use ColorRange::{InRange, Overshoot};
        let joined = |stored: &[Stored]| Stored::join(stored.iter().copied()).unwrap();
        assert_eq!(
            joined(&[srgb(InRange, Format::UNORM8), srgb(Overshoot, Format::F16)]),
            srgb(Overshoot, Format::F16)
        );
        assert_eq!(
            joined(&[
                srgb(InRange, Format::UNORM16),
                srgb(InRange, Format::UNORM8)
            ]),
            srgb(InRange, Format::UNORM16)
        );
        assert_eq!(
            joined(&[srgb(InRange, Format::UNORM16), srgb(InRange, Format::F16)]),
            srgb(InRange, Format::F16)
        );
        assert_eq!(
            joined(&[srgb(InRange, Format::F32), srgb(Overshoot, Format::F16)]),
            srgb(Overshoot, Format::F32),
            "the widest float, overshooting"
        );
        assert_eq!(
            joined(&[srgb(InRange, Format::UNORM8)]),
            srgb(InRange, Format::UNORM8)
        );
    }

    /// Inputs disagreeing on space or alpha do not join; only `Color`s join, and at least one.
    #[test]
    fn a_join_refuses_disagreeing_encodings_and_other_kinds() {
        let linear_premultiplied = Stored::new(
            Encoding::color(
                ColorSpace::LinearSrgb {
                    range: ColorRange::InRange,
                },
                AlphaEncoding::Premultiplied,
            ),
            Format::UNORM16,
        )
        .unwrap();
        assert!(Stored::join([linear_premultiplied, Stored::SRGB_U8_STRAIGHT]).is_err());
        assert!(
            Stored::join([
                Stored::SRGB_U8_STRAIGHT,
                Stored::working_radiance(AlphaEncoding::Straight)
            ])
            .is_err()
        );
        assert!(Stored::join([]).is_err());
    }

    /// A conversion keeps the format where the new encoding admits it, and goes to floats where
    /// it doesn't: sRGB bytes decoded to linear light would band in 8 bits.
    #[test]
    fn a_conversion_keeps_its_format_where_admitted() {
        let linear = Encoding::linear_color(AlphaEncoding::Premultiplied);
        assert_eq!(
            Stored::SRGB_U8_STRAIGHT
                .converted_to(linear)
                .unwrap()
                .format(),
            Format::F16
        );
        assert_eq!(
            srgb(ColorRange::Overshoot, Format::F32)
                .converted_to(linear)
                .unwrap()
                .format(),
            Format::F32
        );
        let premultiplied_srgb = Encoding::color(SRGB_IN_RANGE, AlphaEncoding::Premultiplied);
        assert_eq!(
            Stored::SRGB_U8_STRAIGHT
                .converted_to(premultiplied_srgb)
                .unwrap(),
            Stored::SRGB_U8_PREMULTIPLIED
        );
    }

    /// A conversion's target keeps the arriving format where the reader allows it, else takes
    /// the first format it requires admitting the encoding; nothing known, the working format.
    #[test]
    fn a_conversion_target_prefers_the_arriving_format() {
        let linear = Encoding::linear_color(AlphaEncoding::Premultiplied);
        let floats = StorageFormats::any_of(Format::F16, [Format::F32]);
        let arriving = srgb(ColorRange::Overshoot, Format::F32);
        let target = |arriving, required| {
            Stored::conversion_target(linear, arriving, required)
                .unwrap()
                .format()
        };
        assert_eq!(target(Some(&arriving), Some(&floats)), Format::F32);
        assert_eq!(
            target(Some(&Stored::SRGB_U8_STRAIGHT), Some(&floats)),
            Format::F16
        );
        assert_eq!(target(None, None), Format::WORKING_IMAGE);
        let bytes = StorageFormats::One(Format::UNORM8);
        assert!(Stored::conversion_target(linear, None, Some(&bytes)).is_err());
    }

    /// A colour and a radiance are baked into the working image format, a number and a signed
    /// distance into 32-bit floats - never a colour's format; a sampled integer binding takes no
    /// signed distance.
    #[test]
    fn a_bake_format_per_value_type_and_encoding() {
        use crate::SampleType;
        for colour in [
            Encoding::linear_color(AlphaEncoding::Premultiplied),
            Encoding::relative_radiance(AlphaEncoding::Premultiplied),
        ] {
            assert_eq!(
                Stored::baked(colour, None).unwrap().format(),
                Format::WORKING_IMAGE
            );
        }
        for encoding in [Encoding::Number, Encoding::SignedDistance] {
            assert_eq!(Stored::baked(encoding, None).unwrap().format(), Format::F32);
        }
        let floats = StorageFormats::Sampled(SampleType::Float { filterable: true });
        assert!(
            (Stored::baked(Encoding::SignedDistance, Some(&floats)).unwrap())
                .format()
                .is_float()
        );
        let unsigned = StorageFormats::Sampled(SampleType::Uint);
        assert!(Stored::baked(Encoding::SignedDistance, Some(&unsigned)).is_err());
    }
}
