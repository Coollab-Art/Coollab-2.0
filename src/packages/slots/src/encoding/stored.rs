use super::{AlphaEncoding, Bits, ColorRange, Encoding, Format, Normalisation, Scalar, Transfer};
use crate::ValueType;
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
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Held {
    Value(Encoding),
    Stored(Stored),
}

impl Stored {
    /// An sRGB colour in [0, 1] in 8-bit unorm with premultiplied alpha: what egui blends.
    pub const SRGB_U8_PREMULTIPLIED: Stored = Stored::admitted(
        Encoding::Color {
            transfer: Transfer::Srgb,
            alpha: AlphaEncoding::Premultiplied,
            range: ColorRange::InRange,
        },
        Format::UNORM8,
    );
    /// An sRGB colour in [0, 1] in 8-bit unorm with straight alpha: what a PNG holds.
    pub const SRGB_U8_STRAIGHT: Stored =
        Stored::admitted(Encoding::SRGB_STRAIGHT_IN_RANGE, Format::UNORM8);
    /// sRGB in [0, 1] as `f64`s, without alpha: a Table's colour column.
    pub const SRGB_F64_OPAQUE: Stored = Stored::admitted(
        Encoding::Color {
            transfer: Transfer::Srgb,
            alpha: AlphaEncoding::Opaque,
            range: ColorRange::InRange,
        },
        Format::F64,
    );
    /// sRGB in [0, 1] as `f64`s, with straight alpha: a Table's colour column.
    pub const SRGB_F64_STRAIGHT: Stored =
        Stored::admitted(Encoding::SRGB_STRAIGHT_IN_RANGE, Format::F64);
    /// A colour as a `ColorValue` holds it, in its `f32`s: sRGB with straight alpha, past 1
    /// where it is.
    pub const COLOR_VALUE: Stored = Stored::admitted(
        Encoding::Color {
            transfer: Transfer::Srgb,
            alpha: AlphaEncoding::Straight,
            range: ColorRange::Overshoot,
        },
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
    /// The format images of `Color` and `Radiance` are worked on in.
    pub const WORKING_IMAGE_FORMAT: Format = Format::F16;

    /// `encoding` stored as `format`, a user error where `encoding` doesn't admit it.
    pub fn new(encoding: Encoding, format: Format) -> Result<Stored> {
        encoding.admits(&format)?;
        Ok(Stored { encoding, format })
    }

    /// A pair known to be admitted, for the constants of this module, which its tests verify.
    const fn admitted(encoding: Encoding, format: Format) -> Stored {
        Stored { encoding, format }
    }

    /// The description images of `Color` are worked on in: linear, overshooting, in 16-bit
    /// floats.
    pub const fn working_color(alpha: AlphaEncoding) -> Stored {
        Stored::admitted(Encoding::linear_color(alpha), Self::WORKING_IMAGE_FORMAT)
    }

    /// A linear colour as a shader computes it, in 32-bit floats: what a buffer of colours a
    /// kernel writes holds.
    pub const fn shader_color(alpha: AlphaEncoding) -> Stored {
        Stored::admitted(Encoding::linear_color(alpha), Format::F32)
    }

    /// The description images of `Radiance` are worked on in: relative to the reference white,
    /// in 16-bit floats.
    pub const fn working_radiance(alpha: AlphaEncoding) -> Stored {
        Stored::admitted(
            Encoding::relative_radiance(alpha),
            Self::WORKING_IMAGE_FORMAT,
        )
    }

    /// A CPU `Value` of `value_type` stored (`Encoding::of_cpu_value`, `Format::of_cpu_value`):
    /// `None` for a ValueType whose value is no numbers.
    pub fn of_cpu_value(value_type: ValueType) -> Option<Stored> {
        let encoding = Encoding::of_cpu_value(value_type)?;
        let format = Format::of_cpu_value(value_type)?;
        Some(Stored::admitted(encoding, format))
    }

    /// A shader's value of `value_type` stored, for a ValueType whose encoding has no choice
    /// (`Encoding::of_shader_value`, `Format::of_shader_value`).
    pub fn of_shader_value(value_type: ValueType) -> Option<Stored> {
        let encoding = Encoding::of_shader_value(value_type)?;
        let format = Format::of_shader_value(encoding.value_type())?;
        Some(Stored::admitted(encoding, format))
    }

    /// A shader's value in `encoding`, in the format a shader holds its ValueType in
    /// (`Format::of_shader_value`): an unsupported error for a ValueType no shader value holds.
    pub fn of_shader_encoding(encoding: Encoding) -> Result<Stored> {
        let format = Format::of_shader_value(encoding.value_type())
            .ok_or_else(|| unsupported_error!("a shader value of {:?}", encoding.value_type()))?;
        Stored::new(encoding, format)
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
    /// holding it (`Format::as_float`): what a conversion into `encoding` writes, which keeps a
    /// 16-bit image's precision without widening an 8-bit one more than its new meaning needs.
    pub fn converted_to(&self, encoding: Encoding) -> Result<Stored> {
        if encoding.admits(&self.format).is_ok() {
            return Ok(Stored::admitted(encoding, self.format));
        }
        Stored::new(encoding, self.format.as_float())
            .internal_context("storing a conversion's result")
    }

    /// Whether this data is data in `other`, bit for bit: an encoding holding as `other`'s
    /// (`Encoding::holds_as`), in the same format.
    pub fn holds_as(&self, other: &Stored) -> bool {
        self.format == other.format && self.encoding.holds_as(&other.encoding)
    }

    /// The `Color` description a shader renders the images into: the widest format - a float one
    /// beating a unorm one, 16 bits beating 8 -, a float one overshooting. Errs (internal) on
    /// none, a non-`Color`, or descriptions disagreeing on their transfer or alpha. See
    /// `294-Declared Image Kinds and the Encoding Join.md`.
    pub fn join(stored: impl IntoIterator<Item = Stored>) -> Result<Stored> {
        let mut joined: Option<(Transfer, AlphaEncoding, Format)> = None;
        for each in stored {
            let Encoding::Color {
                transfer, alpha, ..
            } = each.encoding
            else {
                return Err(internal_error!(
                    "joining {each:?}: only `Color` encodings join"
                ));
            };
            joined = Some(match joined {
                None => (transfer, alpha, each.format),
                Some((joined_transfer, joined_alpha, joined_format)) => {
                    if (transfer, alpha) != (joined_transfer, joined_alpha) {
                        return Err(internal_error!(
                            "joining {each:?} with {joined_transfer:?} and {joined_alpha:?}: joined encodings agree on their transfer and alpha"
                        ));
                    }
                    (transfer, alpha, wider_format(joined_format, each.format))
                }
            });
        }
        let (transfer, alpha, format) = joined.internal_context("joining no encoding")?;
        let range = if format.scalar == Scalar::Float {
            ColorRange::Overshoot
        } else {
            ColorRange::InRange
        };
        Stored::new(
            Encoding::Color {
                transfer,
                alpha,
                range,
            },
            format,
        )
        .internal_context("joining colour encodings")
    }
}

/// The wider of two colour formats, for `Stored::join`: a float beats a unorm, more bits beat
/// fewer.
fn wider_format(first: Format, second: Format) -> Format {
    let is_float = |format: &Format| format.scalar == Scalar::Float;
    match (is_float(&first), is_float(&second)) {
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
    /// How the CPU holds one value of `value_type`: stored in the CPU's format where it has one
    /// (`Stored::of_cpu_value`), by its encoding alone where it sits in no format, a text.
    pub fn of_cpu_value(value_type: ValueType) -> Option<Held> {
        match Stored::of_cpu_value(value_type) {
            Some(stored) => Some(Held::Stored(stored)),
            None => Encoding::of_cpu_value(value_type).map(Held::Value),
        }
    }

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

    /// The constants built without `Stored::new` are admitted.
    #[test]
    fn the_named_descriptions_are_admitted() {
        for stored in [
            Stored::SRGB_U8_PREMULTIPLIED,
            Stored::SRGB_U8_STRAIGHT,
            Stored::SRGB_F64_OPAQUE,
            Stored::SRGB_F64_STRAIGHT,
            Stored::COLOR_VALUE,
            Stored::NUMBER_F32,
            Stored::NUMBER_F64,
            Stored::INTEGER_I32,
            Stored::INTEGER_I64,
            Stored::INTEGER_U32,
            Stored::VECTOR2_F32,
            Stored::VECTOR2_F64,
            Stored::VECTOR3_F64,
            Stored::VECTOR4_F32,
            Stored::VECTOR4_F64,
            Stored::INT_VECTOR2_I32,
            Stored::INT_VECTOR2_U32,
            Stored::INT_VECTOR4_I32,
            Stored::INT_VECTOR4_U32,
            Stored::BOOL_U8,
            Stored::working_color(AlphaEncoding::Premultiplied),
            Stored::working_radiance(AlphaEncoding::Straight),
        ] {
            assert!(
                Stored::new(stored.encoding, stored.format).is_ok(),
                "{stored:?}"
            );
        }
        use strum::IntoEnumIterator;
        for value_type in ValueType::iter() {
            for stored in [
                Stored::of_cpu_value(value_type),
                Stored::of_shader_value(value_type),
            ]
            .into_iter()
            .flatten()
            {
                assert!(
                    Stored::new(stored.encoding, stored.format).is_ok(),
                    "{stored:?}"
                );
            }
        }
    }

    fn srgb(range: ColorRange, format: Format) -> Stored {
        Stored::new(
            Encoding::Color {
                transfer: Transfer::Srgb,
                alpha: AlphaEncoding::Straight,
                range,
            },
            format,
        )
        .unwrap()
    }

    /// The join is the widest format, 16 bits beating 8, and a float one always overshoots,
    /// though every input holds [0, 1]: a shader may write past 1.
    #[test]
    fn a_join_is_the_widest_format_and_a_float_one_overshoots() {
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
            srgb(Overshoot, Format::F16)
        );
        assert_eq!(
            joined(&[srgb(InRange, Format::F16)]),
            srgb(Overshoot, Format::F16)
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

    /// Inputs disagreeing on transfer or alpha do not join; only `Color`s join, and at least one.
    #[test]
    fn a_join_refuses_disagreeing_encodings_and_other_kinds() {
        let linear_premultiplied = Stored::new(
            Encoding::Color {
                transfer: Transfer::Linear,
                alpha: AlphaEncoding::Premultiplied,
                range: ColorRange::InRange,
            },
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
        let premultiplied_srgb = Encoding::Color {
            transfer: Transfer::Srgb,
            alpha: AlphaEncoding::Premultiplied,
            range: ColorRange::InRange,
        };
        assert_eq!(
            Stored::SRGB_U8_STRAIGHT
                .converted_to(premultiplied_srgb)
                .unwrap(),
            Stored::SRGB_U8_PREMULTIPLIED
        );
    }
}
