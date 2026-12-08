//! How a value's numbers sit in memory, whatever they mean (`Encoding`).

use serde::{Deserialize, Serialize};
use std::fmt;

/// How a value's numbers sit in memory, the same for every ValueType: what its `Encoding` means
/// aside. Its component count is its ValueType's. A single value on the CPU has the CPU's format
/// (64-bit, `Held::of_cpu_value`), one in a shader the shader's (32-bit); only stored data (an
/// image, a buffer, a vertex attribute) chooses one. Which formats hold which encodings is
/// `Encoding::admits`' to say.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct Format {
    pub scalar: Scalar,
    pub bits: Bits,
    pub normalised: Normalisation,
    pub order: ChannelOrder,
    pub packing: Packing,
}

/// What each component is.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Scalar {
    Float,
    Int,
    Uint,
}

/// The bits of each component, narrowest first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
pub enum Bits {
    Eight,
    Sixteen,
    ThirtyTwo,
    SixtyFour,
}

/// Whether an integer component stands for a fraction: `Unorm` [0, 1] over an unsigned integer's
/// range, `Snorm` [-1, 1] over a signed one's.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Normalisation {
    None,
    Unorm,
    Snorm,
}

/// The order of a four-component value's components in memory.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum ChannelOrder {
    Rgba,
    Bgra,
}

/// Components packed into one word of uneven widths, `None` for components of `bits` each.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Packing {
    None,
    /// Three 10-bit unorm components and a 2-bit alpha.
    Rgb10a2,
    /// Two 11-bit unsigned floats and a 10-bit one, without alpha.
    Rg11b10,
    /// Three 9-bit mantissas sharing a 5-bit exponent, without alpha.
    Rgb9e5,
}

impl Bits {
    pub const fn count(self) -> u32 {
        match self {
            Bits::Eight => 8,
            Bits::Sixteen => 16,
            Bits::ThirtyTwo => 32,
            Bits::SixtyFour => 64,
        }
    }
}

impl Format {
    pub const F16: Format = Format::plain(Scalar::Float, Bits::Sixteen, Normalisation::None);
    pub const F32: Format = Format::plain(Scalar::Float, Bits::ThirtyTwo, Normalisation::None);
    pub const F64: Format = Format::plain(Scalar::Float, Bits::SixtyFour, Normalisation::None);
    pub const I32: Format = Format::plain(Scalar::Int, Bits::ThirtyTwo, Normalisation::None);
    pub const I64: Format = Format::plain(Scalar::Int, Bits::SixtyFour, Normalisation::None);
    /// A byte: what a CPU `bool` sits in.
    pub const U8: Format = Format::plain(Scalar::Uint, Bits::Eight, Normalisation::None);
    pub const U32: Format = Format::plain(Scalar::Uint, Bits::ThirtyTwo, Normalisation::None);
    pub const UNORM8: Format = Format::plain(Scalar::Uint, Bits::Eight, Normalisation::Unorm);
    pub const UNORM16: Format = Format::plain(Scalar::Uint, Bits::Sixteen, Normalisation::Unorm);
    pub const SNORM16: Format = Format::plain(Scalar::Int, Bits::Sixteen, Normalisation::Snorm);

    /// The formats an image is stored in, which runtime's `texture_format_of` gives a texture
    /// format of, narrowest first.
    pub const IMAGE_FORMATS: [Format; 4] =
        [Format::UNORM8, Format::UNORM16, Format::F16, Format::F32];

    /// What a colour, and any image no reader asks a format of, is stored in: 16-bit floats, which
    /// hold a colour past 1 and below 0 at half the size of 32-bit ones.
    pub const OVERSHOOTING_IMAGE: Format = Format::F16;

    /// [`Self::IMAGE_FORMATS`], [`Self::OVERSHOOTING_IMAGE`] first: what stored data no reader
    /// asks a format of is put in, best first.
    pub fn image_formats_best_first() -> impl Iterator<Item = Format> {
        std::iter::once(Format::OVERSHOOTING_IMAGE).chain(
            (Format::IMAGE_FORMATS.into_iter())
                .filter(|format| *format != Format::OVERSHOOTING_IMAGE),
        )
    }

    /// Components of `bits` each, in RGBA order, unpacked.
    pub const fn plain(scalar: Scalar, bits: Bits, normalised: Normalisation) -> Format {
        Format {
            scalar,
            bits,
            normalised,
            order: ChannelOrder::Rgba,
            packing: Packing::None,
        }
    }

    /// `==`, usable in a `const fn`.
    pub const fn equals(&self, other: &Format) -> bool {
        self.scalar as u8 == other.scalar as u8
            && self.bits as u8 == other.bits as u8
            && self.normalised as u8 == other.normalised as u8
            && self.order as u8 == other.order as u8
            && self.packing as u8 == other.packing as u8
    }

    const fn is_unpacked(&self) -> bool {
        matches!(self.packing, Packing::None)
    }

    /// Whether its components are unpacked floats.
    pub const fn is_float(&self) -> bool {
        matches!(self.scalar, Scalar::Float) && self.is_unpacked()
    }

    /// Whether its components are unpacked integers standing for themselves, not for a fraction.
    pub const fn is_integer(&self) -> bool {
        matches!(self.scalar, Scalar::Int | Scalar::Uint)
            && matches!(self.normalised, Normalisation::None)
            && self.is_unpacked()
    }

    /// Whether its components are unpacked integers never below 0.
    pub const fn is_unsigned_integer(&self) -> bool {
        self.is_integer() && matches!(self.scalar, Scalar::Uint)
    }

    /// Whether its components are unpacked fractions of `normalisation`, in 8 or 16 bits: the
    /// normalised formats a texture has.
    pub const fn is_normalised_as(&self, normalisation: Normalisation) -> bool {
        self.normalised as u8 == normalisation as u8
            && !matches!(normalisation, Normalisation::None)
            && self.is_unpacked()
            && matches!(self.bits, Bits::Eight | Bits::Sixteen)
    }

    /// Whether it holds [0, 1] only, its components unorm fractions, packed (`Rgb10a2`) or not.
    pub const fn holds_unit_fractions(&self) -> bool {
        self.is_normalised_as(Normalisation::Unorm) || matches!(self.packing, Packing::Rgb10a2)
    }

    /// Whether its components are unsigned floats packed into one word (`Rg11b10`, `Rgb9e5`):
    /// they hold a colour's channels, past 1 too, but never a negative number nor an alpha.
    pub const fn is_packed_unsigned_float(&self) -> bool {
        matches!(self.packing, Packing::Rg11b10 | Packing::Rgb9e5)
    }

    /// Whether it has a channel for an alpha: every format but the packed ones without.
    pub const fn has_alpha_channel(&self) -> bool {
        !self.is_packed_unsigned_float()
    }

    /// The smallest and largest integer an integer format holds, as `i64`s (a 64-bit unsigned
    /// one up to `i64::MAX`); `None` for any other format.
    pub const fn integer_range(&self) -> Option<(i64, i64)> {
        if !self.is_integer() {
            return None;
        }
        Some(match (self.scalar, self.bits) {
            (Scalar::Int, Bits::Eight) => (i8::MIN as i64, i8::MAX as i64),
            (Scalar::Int, Bits::Sixteen) => (i16::MIN as i64, i16::MAX as i64),
            (Scalar::Int, Bits::ThirtyTwo) => (i32::MIN as i64, i32::MAX as i64),
            (Scalar::Uint, Bits::Eight) => (0, u8::MAX as i64),
            (Scalar::Uint, Bits::Sixteen) => (0, u16::MAX as i64),
            (Scalar::Uint, Bits::ThirtyTwo) => (0, u32::MAX as i64),
            (Scalar::Uint, Bits::SixtyFour) => (0, i64::MAX),
            (Scalar::Int | Scalar::Float, Bits::SixtyFour) | (Scalar::Float, _) => {
                (i64::MIN, i64::MAX)
            }
        })
    }

    /// The float format a value in this one is converted into where a target encoding doesn't
    /// admit it (`Encoding::admits`): 16 bits for a component of 16 or fewer, else as wide as it.
    pub const fn float_to_convert_into(&self) -> Format {
        match self.bits {
            Bits::Eight | Bits::Sixteen => Format::F16,
            Bits::ThirtyTwo => Format::F32,
            Bits::SixtyFour => Format::F64,
        }
    }
}

/// As a user reads it in a message: "16-bit float", "8-bit unorm".
impl fmt::Display for Format {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.packing {
            Packing::None => {
                let kind = match (self.scalar, self.normalised) {
                    (Scalar::Float, _) => "float",
                    (Scalar::Int | Scalar::Uint, Normalisation::Unorm) => "unorm",
                    (Scalar::Int | Scalar::Uint, Normalisation::Snorm) => "snorm",
                    (Scalar::Int, Normalisation::None) => "signed integer",
                    (Scalar::Uint, Normalisation::None) => "unsigned integer",
                };
                write!(formatter, "{}-bit {kind}", self.bits.count())?;
            }
            Packing::Rgb10a2 => write!(formatter, "10-bit unorm with a 2-bit alpha")?,
            Packing::Rg11b10 => write!(formatter, "11 and 10-bit unsigned float")?,
            Packing::Rgb9e5 => write!(formatter, "9-bit float with a shared exponent")?,
        }
        match self.order {
            ChannelOrder::Rgba => Ok(()),
            ChannelOrder::Bgra => write!(formatter, ", in BGRA order"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 64-bit unsigned format's range stops at `i64::MAX`, which an `i64` holds.
    #[test]
    fn an_integer_range_fits_an_i64() {
        assert_eq!(Format::U32.integer_range(), Some((0, i64::from(u32::MAX))));
        assert_eq!(
            Format::I32.integer_range(),
            Some((i64::from(i32::MIN), i64::from(i32::MAX)))
        );
        assert_eq!(
            Format::plain(Scalar::Uint, Bits::SixtyFour, Normalisation::None).integer_range(),
            Some((0, i64::MAX))
        );
        assert_eq!(Format::UNORM8.integer_range(), None);
    }
}
