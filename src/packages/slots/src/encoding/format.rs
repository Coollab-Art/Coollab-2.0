use serde::{Deserialize, Serialize};

/// How a value's numbers sit in memory, the same for every ValueType: what its `Encoding` means
/// aside. Its component count is its ValueType's. A single value on the CPU has the CPU's format
/// (64-bit, `Format::of_cpu_value`), one in a shader the shader's (32-bit); only stored data (an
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
    pub const SNORM8: Format = Format::plain(Scalar::Int, Bits::Eight, Normalisation::Snorm);
    pub const SNORM16: Format = Format::plain(Scalar::Int, Bits::Sixteen, Normalisation::Snorm);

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

    /// Whether its components are unpacked floats.
    pub fn is_float(&self) -> bool {
        self.scalar == Scalar::Float && self.packing == Packing::None
    }

    /// Whether its components are integers standing for themselves, not for a fraction.
    pub fn is_integer(&self) -> bool {
        matches!(self.scalar, Scalar::Int | Scalar::Uint)
            && self.normalised == Normalisation::None
            && self.packing == Packing::None
    }

    /// Whether it holds [0, 1] only: a unorm format, packed or not.
    pub fn is_unorm(&self) -> bool {
        self.normalised == Normalisation::Unorm || self.packing == Packing::Rgb10a2
    }

    /// The float format a value in this one is converted into where a target encoding doesn't
    /// admit it (`Encoding::admits`): 16 bits for a component of 16 or fewer, else as wide as it.
    pub fn as_float(&self) -> Format {
        match self.bits {
            Bits::Eight | Bits::Sixteen => Format::F16,
            Bits::ThirtyTwo => Format::F32,
            Bits::SixtyFour => Format::F64,
        }
    }
}
